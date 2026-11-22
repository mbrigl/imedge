"""Starts a PHP hub and a PHP edge node joined by a peer link, and records the hub's calls.

    python3 crates/imedge-contract-tests/php-mesh.py [--workdir DIR] [--php DIR] [--record FILE]
        [--device-port N] [--silent-port N] [--hub-port N] [--relay-port N] [--tunnel-port N]
        [--edge-port N]

The hub (node, snmp, metrics, and inventory feature, with MariaDB and the central schema) and the
edge node (node, snmp, and metrics feature) run as processes in the Dev Container, with the
services of the baseline benchmark (`bench/baseline.py`). The edge node connects to the hub
through a relay of this script, which ends TLS on both sides and logs every message of the peer
link. `--record` writes the hub's calls from that log, in the form of
`cases/peer-link.json`, once the hub has polled the edge node's change stream past its first
entries.

A Rust node connects to the hub's listener itself, with TLS of its own. Four of the variables
the script prints name that listener, the hub's CA certificate, and the PHP program and control
socket of the hub, through which the node has the PHP node's `sign` command sign its certificate
signing request. The last two name the edge node's UUID and control socket, through which a test
has the edge node connect to the Rust node's listener and call it.

The script also opens a tunnel for a test client: a plain TCP port that it joins, per connection,
to the hub's listener over TLS, with a certificate the hub's CA signed for the UUID it prints.
A client that speaks the framing and the JSON-RPC forms of `schema/php-hub/mesh-protocol.md`
talks there to the PHP hub as a peer would. When everything is ready, the script prints the
environment of the test client and waits for Ctrl-C.

The fixture of the peer link, which `cases/peer-link.json` expects:

- the credential `public` (SNMP v2c, community `public`) with the UUID `CREDENTIAL`, and the
  credential `secure` (SNMPv3, authPriv) with the UUID `SECURE`;
- the target `DEVICE` at 127.0.0.1:26301 (`--device-port`) with `public`, which snmpsim answers with the sample data
  of `bench/sampledata.py`, and the target `SILENT` at 127.0.0.1:26399 (`--silent-port`) with `secure`, where
  nothing answers and whose health the hub holds as `failing`.

Both targets belong to the edge node in the central database. The snmp feature of the analysed
commit refuses the column `snmp_credential.tenant_uuid` of migration 15, so the script drops that
column, as `php-node.py` does (docs/backlog/php-hub-cannot-ship-credentials-of-schema-15.md).

It needs `bench/setup.sh` once and `openssl` for the keys of the relay and the tunnel. Its ports
and its working directory differ from those of `php-node.py` and the baseline benchmark, so they
may run at once; every port is an option, all on 127.0.0.1. Other device ports change the
addresses in a recording.
"""

# LICENSE-PENDING(im-edge/node@65f829b): interface — the peer link: TLS, the netstring framing, the JSON-RPC messages, and the control socket methods of the CA and the listener
# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the metricStore setting and the credentials and targets of snmp.setCredentials and snmp.setKnownTargets
# LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — metrics.createStore
# LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the dsn setting, the hub's calls over a peer link, and the rows of datanode, snmp_credential, snmp_agent, and snmp_target_health

import argparse
import json
import os
import re
import shutil
import signal
import socket
import ssl
import subprocess
import sys
import threading
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, "bench"))

import baseline  # noqa: E402

CREDENTIAL = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a01"
SECURE = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a02"
DEVICE = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a03"
SILENT = "7c2e4a10-3b5d-4e6f-8a9b-0c1d2e3f4a04"
DEVICE_ADDRESS = ("127.0.0.1", 26301)
SILENT_ADDRESS = ("127.0.0.1", 26399)
HUB_LISTENER = ("127.0.0.1", 26661)
RELAY = ("127.0.0.1", 26662)
TUNNEL = ("127.0.0.1", 26663)
EDGE_LISTENER = ("127.0.0.1", 26664)
# The lifecycle "Business as usual" and the environment "Production" of the central schema.
LIFECYCLE = "d71539b650f25ccf804f2980b8d8217b"
ENVIRONMENT = "b8ac93707916500d8d5f49a769f51ad4"


def hexuuid(text):
    return "0x" + uuid.UUID(text).hex


def ip_hex(address):
    return "0x" + bytes(int(part) for part in address.split(".")).hex()


def fixture_rows(node_uuid, node_name):
    agents = []
    for agent, credential, (address, port), label in (
            (DEVICE, CREDENTIAL, DEVICE_ADDRESS, "device"),
            (SILENT, SECURE, SILENT_ADDRESS, "silent")):
        agents.append(
            f"({hexuuid(agent)}, {hexuuid(credential)}, {hexuuid(node_uuid)}, 0x{LIFECYCLE}, "
            f"0x{ENVIRONMENT}, {ip_hex(address)}, 'ipv4', {port}, '{label}')")
    return (
        "INSERT INTO datanode (uuid, label, db_stream_position) VALUES "
        f"({hexuuid(node_uuid)}, '{node_name}', '0-0');"
        "INSERT INTO snmp_credential (credential_uuid, credential_name, snmp_version, "
        "security_name, security_level, auth_protocol, auth_key, priv_protocol, priv_key) VALUES "
        f"({hexuuid(CREDENTIAL)}, 'public', '2c', 'public', 'noAuthNoPriv', NULL, NULL, NULL, "
        f"NULL), ({hexuuid(SECURE)}, 'secure', '3', 'monitor', 'authPriv', 'sha256', "
        "'auth-passphrase', 'aes128', 'priv-passphrase');"
        "INSERT INTO snmp_agent (agent_uuid, credential_uuid, datanode_uuid, lifecycle_uuid, "
        "environment_uuid, ip_address, ip_protocol, snmp_port, label) VALUES "
        + ", ".join(agents) + ";"
        f"INSERT INTO snmp_target_health (uuid, state) VALUES ({hexuuid(SILENT)}, 'failing');")


class Keys:
    """Keys and certificates the hub's CA signs, for the relay and the tunnel."""

    def __init__(self, hub, directory):
        self.hub = hub
        self.dir = directory
        os.makedirs(directory, exist_ok=True)
        self.ca = os.path.join(directory, "ca.pem")
        with open(self.ca, "w", encoding="ascii") as handle:
            handle.write(hub.rpc("ca.getCaCertificate"))

    def signed(self, common_name):
        """A key and a certificate of the hub's CA for `common_name`, as paths."""
        key = os.path.join(self.dir, f"{common_name}.key")
        csr = os.path.join(self.dir, f"{common_name}.csr")
        subprocess.run(["openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes", "-keyout", key,
                        "-subj", f"/CN={common_name}", "-out", csr],
                       check=True, capture_output=True)
        with open(csr, encoding="ascii") as handle:
            certificate = self.hub.rpc("ca.sign", [handle.read()])
        cert = os.path.join(self.dir, f"{common_name}.pem")
        with open(cert, "w", encoding="ascii") as handle:
            handle.write(certificate)
        return cert, key

    def server(self, common_name):
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(*self.signed(common_name))
        context.load_verify_locations(self.ca)
        context.verify_mode = ssl.CERT_REQUIRED
        return context

    def client(self, common_name):
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.load_cert_chain(*self.signed(common_name))
        context.load_verify_locations(self.ca)
        # The PHP nodes check the chain, not the name (schema/php-hub/mesh-protocol.md).
        context.check_hostname = False
        return context


def frames(buffer):
    """Splits the complete netstrings off a bytearray, as a list of payloads."""
    found = []
    while True:
        colon = buffer.find(b":")
        if colon < 0:
            return found
        length = int(buffer[:colon])
        end = colon + 1 + length
        if len(buffer) <= end:
            return found
        if buffer[end:end + 1] != b",":
            raise ValueError("a netstring not ended by a comma")
        found.append(bytes(buffer[colon + 1:end]))
        del buffer[:end + 1]


def pump(source, sink, on_frame=None):
    """Copies bytes from one socket to the other until either closes."""
    buffer = bytearray()
    try:
        while True:
            data = source.recv(65536)
            if not data:
                break
            sink.sendall(data)
            if on_frame is not None:
                buffer.extend(data)
                for payload in frames(buffer):
                    on_frame(payload)
    except OSError:
        pass
    finally:
        for sock in (source, sink):
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


def serve(address, accept):
    """Listens on `address` and hands each connection to `accept` in a thread of its own."""
    listener = socket.create_server(address, reuse_port=False)

    def loop():
        while True:
            conn, _ = listener.accept()
            threading.Thread(target=accept, args=(conn,), daemon=True).start()

    threading.Thread(target=loop, daemon=True).start()
    return listener


class Relay:
    """Ends TLS from the edge node and to the hub, and logs each message with its direction."""

    def __init__(self, keys, hub_uuid, node_uuid):
        self.inbound = keys.server(hub_uuid)
        self.outbound = keys.client(node_uuid)
        self.log = []
        self.lock = threading.Lock()

    def note(self, direction):
        def on_frame(payload):
            with self.lock:
                self.log.append((time.time(), direction, json.loads(payload)))
        return on_frame

    def accept(self, conn):
        edge = self.inbound.wrap_socket(conn, server_side=True)
        hub = self.outbound.wrap_socket(socket.create_connection(HUB_LISTENER))
        threading.Thread(target=pump, args=(edge, hub, self.note("node->hub")),
                         daemon=True).start()
        pump(hub, edge, self.note("hub->node"))

    def messages(self):
        with self.lock:
            return list(self.log)


class Tunnel:
    """Joins a plain TCP connection to the hub's listener over TLS, as the peer `peer_uuid`."""

    def __init__(self, keys, peer_uuid):
        self.context = keys.client(peer_uuid)

    def accept(self, conn):
        hub = self.context.wrap_socket(socket.create_connection(HUB_LISTENER))
        threading.Thread(target=pump, args=(conn, hub), daemon=True).start()
        pump(hub, conn)


def start_node(bench, features, settings=None):
    home = os.path.join(bench.home, ".imedge")
    os.makedirs(os.path.join(home, "features-enabled"), exist_ok=True)
    os.makedirs(os.path.join(home, "feature"), exist_ok=True)
    for name in features:
        link = os.path.join(home, "features-enabled", name)
        if not os.path.exists(link):
            os.symlink(os.path.join(baseline.CACHE, f"{name}-feature"), link)
    for name, value in (settings or {}).items():
        with open(os.path.join(home, "feature", f"{name}.json"), "w", encoding="utf-8") as handle:
            json.dump(value, handle)
    bench.start_node()


def with_store(bench, features, name):
    """Starts a node named `name` whose snmp feature has a metric store.

    A PHP node takes the host name for its name; the hub refuses to register a second node of
    the same name, so the edge node gets a name of its own.
    """
    start_node(bench, features)
    store = os.path.join(bench.work, "metrics")
    bench.rpc_when_ready("metrics.createStore", ["snmp", store])
    bench.stop_node()
    path = os.path.join(bench.home, ".imedge", "node.json")
    with open(path, encoding="utf-8") as handle:
        config = json.load(handle)
    config["name"] = name
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(config, handle)
    start_node(bench, features, {"snmp": {"metricStore": store}})


def when_connections_ready(bench, method, params=None, timeout=120):
    """Calls a method of the node's peer links, waiting until the node has set them up."""
    deadline = time.monotonic() + timeout
    while True:
        try:
            return bench.rpc(method, params)
        except baseline.phpnode.RpcError as error:
            if "before initialization" not in str(error) or time.monotonic() > deadline:
                raise
        time.sleep(0.5)


def trust(node, hub, ca_pem, listener):
    """Has the hub's CA sign the node's certificate and makes the node trust that CA.

    A PHP node creates its key with a self-signed certificate when it first listens or connects,
    and it listens without checking peers while that certificate is self-signed, so the node
    listens once to create the key and listens again once its certificate is signed.
    """
    socket_address = f"{listener[0]}:{listener[1]}"
    when_connections_ready(node, "node.listen", [socket_address, False])
    node.rpc("node.stopListening", [socket_address, False])
    csr = node.rpc("node.getCsr")
    node.rpc("node.setSignedCertificate", [hub.rpc("ca.sign", [csr])])
    node.rpc("node.addTrustedCa", [ca_pem])


def set_ports(args):
    """Takes the ports of the command line into the addresses the fixture uses."""
    global DEVICE_ADDRESS, SILENT_ADDRESS, HUB_LISTENER, RELAY, TUNNEL, EDGE_LISTENER
    DEVICE_ADDRESS = ("127.0.0.1", args.device_port)
    SILENT_ADDRESS = ("127.0.0.1", args.silent_port)
    HUB_LISTENER = ("127.0.0.1", args.hub_port)
    RELAY = ("127.0.0.1", args.relay_port)
    TUNNEL = ("127.0.0.1", args.tunnel_port)
    EDGE_LISTENER = ("127.0.0.1", args.edge_port)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--workdir", default="/var/tmp/imedge-mesh")
    parser.add_argument("--php", default=os.path.join(REPO, ".scratch", "bench", "php"),
                        help="the clones of the PHP repositories with their vendor directories")
    parser.add_argument("--record", help="write the hub's calls to this file")
    parser.add_argument("--raw", help="write every relayed message to this file as JSON lines")
    ports = {"device": DEVICE_ADDRESS, "silent": SILENT_ADDRESS, "hub": HUB_LISTENER,
             "relay": RELAY, "tunnel": TUNNEL, "edge": EDGE_LISTENER}
    helps = {"device": "the simulated device", "silent": "the target where nothing answers",
             "hub": "the hub's listener", "relay": "the relay the edge node connects to",
             "tunnel": "the tunnel of the test client",
             "edge": "the edge node's listener, used once to create its key"}
    for name, (_, port) in ports.items():
        parser.add_argument(f"--{name}-port", type=int, default=port, help=helps[name])
    args = parser.parse_args()
    set_ports(args)
    baseline.CACHE = os.path.abspath(args.php)
    if os.path.exists(args.workdir):
        if not os.path.exists(os.path.join(args.workdir, baseline.MARKER)):
            sys.exit(f"{args.workdir} exists and is not a working directory of the harness")
        shutil.rmtree(args.workdir)
    os.makedirs(args.workdir)
    open(os.path.join(args.workdir, baseline.MARKER), "w", encoding="ascii").close()

    options = argparse.Namespace(walk=None, simulators=1)
    hub = baseline.Bench(options, os.path.join(args.workdir, "hub"))
    edge = baseline.Bench(options, os.path.join(args.workdir, "edge"))
    for bench in (hub, edge):
        os.makedirs(bench.work)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    try:
        hub.start_mariadb()
        data = os.path.join(hub.work, "sim", "data")
        os.makedirs(data, exist_ok=True)
        baseline.sampledata.write(os.path.join(data, "public.snmprec"), clock=False)
        hub.start_simulator("device", [f"{DEVICE_ADDRESS[0]}:{DEVICE_ADDRESS[1]}"])

        with_store(edge, ("snmp", "metrics"), "edge-node")
        node_uuid = edge.rpc("node.getUuid")
        node_name = edge.rpc("node.getName")
        start_node(hub, ("snmp", "metrics", "inventory"), {"inventory": {
            "dsn": f"mysql:unix_socket={hub.db_socket};dbname=imedge",
            "username": "imedge", "password": "imedge"}})
        hub_uuid = hub.rpc("node.getUuid")
        baseline.wait_for(
            lambda: hub.sql(f"SELECT 1 FROM datanode WHERE uuid = {hexuuid(hub_uuid)}",
                            "imedge"), 120, "the registration of the hub")
        hub.sql("ALTER TABLE snmp_credential DROP COLUMN tenant_uuid", "imedge")
        hub.sql(fixture_rows(node_uuid, node_name), "imedge")

        keys = Keys(hub, os.path.join(args.workdir, "keys"))
        with open(keys.ca, encoding="ascii") as handle:
            ca_pem = handle.read()
        trust(hub, hub, ca_pem, HUB_LISTENER)
        trust(edge, hub, ca_pem, EDGE_LISTENER)
        hub.rpc("node.listen", [f"{HUB_LISTENER[0]}:{HUB_LISTENER[1]}", False])
        relay = Relay(keys, hub_uuid, node_uuid)
        serve(RELAY, relay.accept)
        client_uuid = str(uuid.uuid4())
        tunnel = Tunnel(keys, client_uuid)
        serve(TUNNEL, tunnel.accept)
        edge.rpc("node.connect", [f"{RELAY[0]}:{RELAY[1]}", False])

        def polled_twice():
            calls = [m for _, d, m in relay.messages()
                     if d == "hub->node" and m.get("method") == "node.streamDbChanges"]
            return len(calls) >= 4

        baseline.wait_for(polled_twice, 600, "the hub polling the change stream")
        if args.raw:
            with open(args.raw, "w", encoding="utf-8") as handle:
                for at, direction, message in relay.messages():
                    handle.write(json.dumps({"at": at, "direction": direction,
                                             "message": message}) + "\n")
        if args.record:
            record(relay.messages(), args.record, {
                "hub": hub_uuid, "node": node_uuid, "name": node_name,
                "hubName": hub.rpc("node.getName")})
        print(f"IMEDGE_MESH_PEER={TUNNEL[0]}:{TUNNEL[1]} IMEDGE_MESH_SELF={client_uuid} "
              f"IMEDGE_MESH_HUB={hub_uuid} IMEDGE_MESH_HUB_NAME={hub.rpc('node.getName')} "
              f"IMEDGE_MESH_LISTENER={HUB_LISTENER[0]}:{HUB_LISTENER[1]} "
              f"IMEDGE_MESH_CA={keys.ca} IMEDGE_MESH_PHP={hub.php} "
              f"IMEDGE_MESH_HUB_SOCKET={hub.control} "
              f"IMEDGE_MESH_EDGE={node_uuid} IMEDGE_MESH_EDGE_SOCKET={edge.control}",
              flush=True)
        while True:
            time.sleep(3600)
    except KeyboardInterrupt:
        pass
    finally:
        for bench in (edge, hub):
            bench.processes.stop_all()
        baseline.reap(args.workdir, grace=10)


COMMENT = ("The messages of a peer link between a PHP hub and a PHP edge node, from the moment "
           "TLS is up, in the order the relay of php-mesh.py saw them: the routing message each "
           "side sends first, then the hub's calls to the node. Ids are renumbered in order of "
           "appearance, and the variables stand for what belongs to one run.")


def abstract(value, names):
    """Replaces each text of `names` (text to variable) by `${variable}`, in strings and keys."""
    if isinstance(value, str):
        for text, name in sorted(names.items(), key=lambda item: -len(item[0])):
            value = value.replace(text, "${" + name + "}")
        return value
    if isinstance(value, list):
        return [abstract(item, names) for item in value]
    if isinstance(value, dict):
        return {abstract(key, names): abstract(item, names) for key, item in value.items()}
    return value


def record(messages, path, variables):
    """Writes the relayed messages in the form of cases/peer-link.json.

    It keeps what the tests read: the names of the node's methods without their descriptions,
    and the first entry of a change stream answer with the position of its last entry.
    """
    names = {variables["hub"]: "hub", variables["node"]: "node"}
    ids, kept, methods = {}, [], {}
    for _, direction, message in messages:
        message = dict(message)
        if "id" in message and message["id"] is not None:
            message["id"] = ids.setdefault(message["id"], len(ids) + 1)
        sender = "hub" if direction == "hub->node" else "node"
        note = None
        if "method" in message:
            methods[(sender, message["id"])] = message["method"]
        else:
            method = methods.get(("node" if sender == "hub" else "hub", message["id"]))
            result = message.get("result")
            if method == "node.getDirectlyConnectedNodes" and isinstance(result, dict):
                for key, entry in result.items():
                    if entry["peerAddress"].startswith("process://"):
                        names[key] = "worker"
            if method == "node.getAvailableMethods":
                message["result"] = {name: {} for name in result}
                note = "the names of the methods only; each value describes its method"
            if method == "node.streamDbChanges" and result:
                entries = result[1]
                names.setdefault(entries[0][0], "first")
                names.setdefault(entries[-1][0], "last")
                if len(entries) > 1:
                    message["result"] = [result[0], entries[:1]]
                    note = f"the first of {len(entries)} entries"
        entry = {"from": sender, "message": message}
        if note:
            entry["abridged"] = note
        kept.append(entry)
    # The address of a worker process names its process id.
    out = json.loads(re.sub(r"process:///[0-9]+", "process:///${pid}",
                            json.dumps(abstract(kept, names))))
    with open(path, "w", encoding="utf-8") as handle:
        json.dump({"comment": COMMENT, "name": variables["name"], "messages": out}, handle,
                  indent=2, sort_keys=True)
        handle.write("\n")


if __name__ == "__main__":
    main()
