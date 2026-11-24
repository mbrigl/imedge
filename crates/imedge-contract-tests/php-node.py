"""Starts a PHP node in the contract fixture and keeps it running.

    python3 crates/imedge-contract-tests/php-node.py [--workdir DIR] [--php DIR]

The node, MariaDB with the central schema, and snmpsim run as processes in the Dev Container,
as the baseline benchmark runs them (`bench/baseline.py`, whose services this script reuses).
When the node is ready, the script prints the socket and the fixture variables as arguments of
`cargo run -p imedge-contract-tests --bin imedge-contract -- run|record`, and waits for Ctrl-C.
A run against this node adds `--php`, so that a case that deviates from the PHP node on purpose
expects the PHP node's response its deviation records and is reported as deviating.
`--php` names the clones of the PHP repositories at the commits of `bench/php-node.json`, with
their vendor directories, as the baseline benchmark fetches them.

The contract fixture, which every node the suite runs against must hold:

- one credential `public` (SNMP v2c, community `public`) with the UUID `CREDENTIAL`;
- the device `DEVICE` at 127.0.0.1:26101, which snmpsim answers with the sample data of
  `bench/sampledata.py`, and the device `SILENT` at 127.0.0.1:26199, where nothing answers;
- three discovery responders at 127.203.0.1-3:161 with the same data;
- a metric store named `snmp` that holds the RRD files of `DEVICE`; the variable `file` names
  one RRD file of the store, `ds` its first data source.

For the PHP node, both devices are rows of the central database, which the inventory feature
ships to the node. The snmp feature of the analysed commit refuses the column
`snmp_credential.tenant_uuid` of migration 15, so the script drops that column once the node
has migrated (docs/backlog/php-hub-cannot-ship-credentials-of-schema-15.md).

It needs `bench/setup.sh` once, and sudo for the relay of the responders on port 161. Its ports
and its working directory differ from those of the baseline benchmark, so both may run at once.
"""

# LICENSE-PENDING(im-edge/node@65f829b): interface — the home directory layout and the control socket
# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the metricStore setting and the community of a credential
# LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — metrics.createStore and the data directory of a store
# LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the dsn setting and the rows of snmp_credential and snmp_agent

import argparse
import glob
import json
import os
import select
import shutil
import signal
import socket
import subprocess
import sys
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, "bench"))

import baseline  # noqa: E402

CREDENTIAL = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e01"
DEVICE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e02"
SILENT = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e03"
DEVICE_ADDRESS = ("127.0.0.1", 26101)
SILENT_ADDRESS = ("127.0.0.1", 26199)
RESPONDERS = [f"127.203.0.{i}:161" for i in (1, 2, 3)]
RELAY_BASE_PORT = 26161
# The lifecycle "Business as usual" and the environment "Production" of the central schema.
LIFECYCLE = "d71539b650f25ccf804f2980b8d8217b"
ENVIRONMENT = "b8ac93707916500d8d5f49a769f51ad4"


def hexuuid(text):
    return "0x" + uuid.UUID(text).hex


def ip_hex(address):
    return "0x" + bytes(int(part) for part in address.split(".")).hex()


def fixture_rows(node_uuid):
    agents = []
    for agent, (address, port), label in ((DEVICE, DEVICE_ADDRESS, "device"),
                                          (SILENT, SILENT_ADDRESS, "silent")):
        agents.append(
            f"({hexuuid(agent)}, {hexuuid(CREDENTIAL)}, {hexuuid(node_uuid)}, 0x{LIFECYCLE}, "
            f"0x{ENVIRONMENT}, {ip_hex(address)}, 'ipv4', {port}, '{label}')")
    return (
        "INSERT INTO snmp_credential (credential_uuid, credential_name, snmp_version, "
        f"security_name, security_level) VALUES ({hexuuid(CREDENTIAL)}, 'public', '2c', "
        "'public', 'noAuthNoPriv');"
        "INSERT INTO snmp_agent (agent_uuid, credential_uuid, datanode_uuid, lifecycle_uuid, "
        "environment_uuid, ip_address, ip_protocol, snmp_port, label) VALUES "
        + ", ".join(agents) + ";")


def rrd_file(store):
    """An RRD file of the store and one of its data sources, as relative path and name."""
    data = os.path.join(store, "rrdcached", "data")
    for path in sorted(glob.glob(os.path.join(data, "**", "*.rrd"), recursive=True)):
        info = subprocess.run(["rrdtool", "info", path], capture_output=True, text=True,
                              check=False).stdout
        for line in info.splitlines():
            if line.startswith("ds[") and line.endswith("].index = 0"):
                return os.path.relpath(path, data), line[3:line.index("]")]
    return None, None


def start_responders(bench):
    """The discovery responders: snmpsim on unprivileged ports, and a relay on port 161 for each.

    snmpsim 1.2 drops its privileges before it binds, so it cannot listen on port 161 itself, and
    the discovery of the PHP node sends to port 161 only. The relay binds port 161 through sudo,
    drops to the invoking user, and passes each datagram on and the answer back.
    """
    backends = [f"{address.rsplit(':', 1)[0]}:{RELAY_BASE_PORT + i}"
                for i, address in enumerate(RESPONDERS)]
    bench.start_simulator("discovery", backends)
    args = ["sudo", "-n", sys.executable, "-I", os.path.abspath(__file__), "relay"]
    args += [f"{front}={back}" for front, back in zip(RESPONDERS, backends)]
    process = bench.processes.start(args, os.path.join(bench.work, "relay.log"), sudo=True)
    host, port = RESPONDERS[-1].rsplit(":", 1)
    baseline.wait_for(lambda: baseline.alive(process, "relay")
                      and baseline.snmp_answers(host, int(port)), 60, "the discovery responders")


def relay(pairs):
    """Relays UDP datagrams from each front address to its back address and the answers back."""
    fronts, backs = {}, {}
    for pair in pairs:
        front, back = (part.rsplit(":", 1) for part in pair.split("="))
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.bind((front[0], int(front[1])))
        fronts[sock] = (back[0], int(back[1]))
    os.setgid(int(os.environ.get("SUDO_GID", os.getgid())))
    os.setuid(int(os.environ.get("SUDO_UID", os.getuid())))
    while True:
        ready, _, _ = select.select(list(fronts) + list(backs), [], [])
        for sock in ready:
            data, peer = sock.recvfrom(65536)
            if sock in fronts:
                out = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
                backs[out] = (sock, peer, time.monotonic())
                out.sendto(data, fronts[sock])
            else:
                front, client, _ = backs.pop(sock)
                front.sendto(data, client)
                sock.close()
        for out, (_, _, since) in list(backs.items()):
            if time.monotonic() - since > 30:
                backs.pop(out)
                out.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--workdir", default="/var/tmp/imedge-contract")
    parser.add_argument("--php", default=os.path.join(REPO, ".scratch", "bench", "php"),
                        help="the clones of the PHP repositories with their vendor directories")
    args = parser.parse_args()
    baseline.CACHE = os.path.abspath(args.php)
    if os.path.exists(args.workdir):
        if not os.path.exists(os.path.join(args.workdir, baseline.MARKER)):
            sys.exit(f"{args.workdir} exists and is not a working directory of the harness")
        shutil.rmtree(args.workdir)
    os.makedirs(args.workdir)
    open(os.path.join(args.workdir, baseline.MARKER), "w", encoding="ascii").close()

    bench = baseline.Bench(argparse.Namespace(walk=None, simulators=1), args.workdir)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    try:
        bench.start_mariadb()
        data = os.path.join(args.workdir, "sim", "data")
        os.makedirs(data, exist_ok=True)
        baseline.sampledata.write(os.path.join(data, "public.snmprec"), clock=False)
        bench.start_simulator("device", [f"{DEVICE_ADDRESS[0]}:{DEVICE_ADDRESS[1]}"])
        start_responders(bench)

        features = os.path.join(bench.home, ".imedge", "features-enabled")
        settings = os.path.join(bench.home, ".imedge", "feature")
        os.makedirs(features)
        os.makedirs(settings)
        for name in ("snmp", "metrics", "inventory"):
            os.symlink(os.path.join(baseline.CACHE, f"{name}-feature"),
                       os.path.join(features, name))
        with open(os.path.join(settings, "inventory.json"), "w", encoding="utf-8") as handle:
            json.dump({"dsn": f"mysql:unix_socket={bench.db_socket};dbname=imedge",
                       "username": "imedge", "password": "imedge"}, handle)
        bench.start_node()
        store = os.path.join(args.workdir, "metrics")
        bench.rpc_when_ready("metrics.createStore", ["snmp", store])
        bench.stop_node()
        with open(os.path.join(settings, "snmp.json"), "w", encoding="utf-8") as handle:
            json.dump({"metricStore": store}, handle)
        bench.start_node()
        node_uuid = bench.rpc("node.getUuid")
        baseline.wait_for(
            lambda: bench.sql(f"SELECT 1 FROM datanode WHERE uuid = {hexuuid(node_uuid)}",
                              "imedge"), 120, "the registration of the node")
        # The snmp feature at the analysed commit builds a credential from every column of its
        # row and refuses the column tenant_uuid that migration 15 added, so the inventory
        # feature could ship no credential of the central database. The fixture drops the
        # column after the node migrated; the node does not add it again.
        bench.sql("ALTER TABLE snmp_credential DROP COLUMN tenant_uuid", "imedge")
        bench.sql(fixture_rows(node_uuid), "imedge")
        bench.rpc_when_ready("inventory.shipConfigForLocalFeatures")
        baseline.log("waiting for the RRD files of the device")
        found = {}

        def has_file():
            found["file"], found["ds"] = rrd_file(store)
            return found["file"] is not None

        baseline.wait_for(has_file, 600, "an RRD file of the device")
        # A few updates, so that the file holds values the suite reads.
        time.sleep(90)
        print(f"socket: {bench.control}")
        print(f"--socket {bench.control} --var credential={CREDENTIAL} --var device={DEVICE} "
              f"--var silent={SILENT} --var file={found['file']} --var ds={found['ds']} "
              f"--var deviceAddress={DEVICE_ADDRESS[0]}:{DEVICE_ADDRESS[1]}", flush=True)
        while True:
            time.sleep(3600)
    except KeyboardInterrupt:
        pass
    finally:
        bench.processes.stop_all()
        # The node starts its Redis instances and rrdcached in sessions of their own.
        baseline.reap(args.workdir, grace=10)


if __name__ == "__main__":
    if sys.argv[1:2] == ["relay"]:
        relay(sys.argv[2:])
    else:
        main()
