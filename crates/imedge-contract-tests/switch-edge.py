"""Switches one of two PHP edge nodes of a PHP hub to the Rust node and back, by the runbook.

    python3 crates/imedge-contract-tests/switch-edge.py [--workdir DIR] [--binary PATH]
        [--php-wait SECONDS] [--rust-wait SECONDS] [--back-wait SECONDS] [--compare PATH]
        [--change] [--hub-position]

Ticket 21: the PHP hub of `php-mesh.py`, with its MariaDB, serves its PHP edge node, the first,
and a second PHP edge node this script starts, which polls a target of its own at the address of
the first node's device. After `--php-wait` seconds the script switches the second node to the
Rust node as the README's runbook does, while the first keeps running PHP:

1. it asks the hub for its node UUID (`node.getUuid`);
2. it waits until the hub has read the PHP node's stream to its last position, has the PHP
   node's Redis servers save their data, and stops the PHP node;
3. it runs `imedge migrate-php` on the PHP node's home directory, which reads the hub's
   position from its database through `mariadb`, or with `--hub-position` takes the position
   the script read at the hub after the stop, and starts the Rust node from the configuration
   the migration wrote.

After `--rust-wait` seconds it checks that the hub reads the change stream of the Rust node and
of the first PHP node without error, that no row the hub held for the second node's target is
lost, that the hub holds no second RRD file of an instance and no create of a file it holds, and
that the Rust node writes into the RRD files the PHP node created. With `--compare` it runs
`imedge-shadow-compare` of the first node against the Rust node, whose targets share an address,
and keeps its report; its differences are information, not a check. Then it takes the node back
with `packaging/imedge-rollback-php.sh`, whose package steps the script stands in for (the Dev
Container has neither systemd nor dnf), starts the PHP node again, and after `--back-wait`
seconds checks the same of the PHP node: its UUID, its stream read without error, no row lost,
its RRD files written, and the hub the same process as before.

The script needs `php-mesh.py` running and its `IMEDGE_MESH_*` variables exported. It writes a
report to `<workdir>/report.json` and exits 0 when every check holds.

Ticket 37: with `--change` the device changes while neither second node polls it, after the PHP
node stopped and before the Rust node starts: the script replaces the simulator of `php-mesh.py`
on the device's address by one of its own, whose sysLocation and one ifAlias differ and whose
last interface is gone. The first, PHP node polls the changed device too, so its rows at the hub
are the PHP hub's own answer to the change. The script then checks that the hub holds the moved
location and no row of the gone interface for the Rust node's target, that every row it holds
for that target equals the first node's row of the same key, that it logged no duplicate create
of a row of a scenario's table, and that no other row was lost. The comparison leaves out the
columns `VARYING` names, which differ for reasons of their own. The device stays changed until
`php-mesh.py` stops.

Verifies: OPS-edges-switch-one-by-one, API-mixed-operation-compatible
"""

# Mirrors im-edge/node@65f829b: the home directory of a PHP node, its Redis
# sockets, node.getUuid, and node.connect
# Mirrors im-edge/inventory-feature@5701d2b: the rows of datanode, snmp_agent,
# and the tables of the hub the check reads

import argparse
import getpass
import importlib.util
import json
import os
import shutil
import signal
import subprocess
import sys
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, "bench"))

import baseline  # noqa: E402
import phpnode  # noqa: E402
import sampledata  # noqa: E402

# The second node's target, new in each run, since the hub's database keeps the rows of earlier
# runs.
TARGET = str(uuid.uuid4())
EDGE_LISTENER = ("127.0.0.1", 26665)
# The second node's name, new in each run too, since the hub registers a name once.
NAME = f"edge-two-{uuid.uuid4().hex[:6]}"


def module(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


mesh = module("php_mesh", "php-mesh.py")
hub_rows = module("hub_rows", "hub-rows.py")

# What --change changes: the location, the alias of port 3, and the last interface, which goes.
MOVED = "bench rack, moved"
ALIAS = "port 3, uplink"
GONE = str(sampledata.INTERFACES)
# The tables whose rows of the gone interface go, and the columns left out of the comparison
# with the first node's rows: the sensors' values, which the simulator varies over time, and their
# display units, which the device answers as a number that the PHP node writes as its digits and
# the Rust node not at all (docs/backlog/text-of-a-mistyped-value-dropped.md).
INTERFACE_TABLES = ("snmp_interface_config", "snmp_interface_status")
VARYING = ("sensor_value", "sensor_units_display")


class Hub:
    """The PHP hub of php-mesh.py, through its control socket and its database."""

    def __init__(self):
        self.socket = os.environ["IMEDGE_MESH_HUB_SOCKET"]
        self.uuid = os.environ["IMEDGE_MESH_HUB"]
        self.listener = os.environ["IMEDGE_MESH_LISTENER"]
        self.work = os.path.dirname(os.path.dirname(self.socket))
        self.db = os.path.join(self.work, "mysql.sock")
        self.log = os.path.join(self.work, "node.log")

    def rpc(self, method, params=None):
        client = phpnode.ControlSocket(self.socket)
        try:
            return client.request(method, params)
        finally:
            client.close()

    def sql(self, statement):
        return hub_rows.mariadb(self.db, statement)

    def position(self, node):
        """The position the hub stored for the node, and its stream error."""
        row = self.sql("SELECT db_stream_position, IFNULL(db_stream_error, '') FROM datanode "
                       f"WHERE uuid = UNHEX('{node.replace('-', '')}')")
        return (row[0][0], row[0][1]) if row else (None, "no datanode row")

    def pid(self):
        """The main process of the hub: the PHP node's daemon that runs in its directory, which
        names itself IMEdgeNode."""
        found = []
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                cwd = os.readlink(f"/proc/{pid}/cwd")
                with open(f"/proc/{pid}/cmdline", "rb") as handle:
                    words = handle.read().split(b"\0")
            except OSError:
                continue
            if cwd == self.work and (b"daemon" in words or words[0] == b"IMEdgeNode"):
                found.append(int(pid))
        return min(found) if found else None


def position_ms(position):
    return int(position.split("-")[0]) if position else 0


def snapshot(hub):
    """The keys of the rows the hub holds for the target, by table, and its RRD files."""
    tables = {}
    for table, column in hub_rows.TABLES.items():
        found = hub_rows.rows(hub.db, table, column, TARGET)
        tables[table] = sorted(json.dumps({k: v for k, v in r.items()
                                           if "index" in k or k == "uuid"}, sort_keys=True)
                               for r in found)
    files = hub_rows.mariadb(hub.db, "SELECT HEX(uuid), measurement_name, IFNULL(instance, ''), "
                             "filename FROM rrd_file WHERE device_uuid = "
                             f"UNHEX('{TARGET.replace('-', '')}')")
    return {"tables": tables,
            "files": {f"{m}/{i}": {"uuid": u, "filename": f} for u, m, i, f in files},
            "file_rows": len(files)}


def lost(before, after, changed=False):
    """What `after` lacks of `before`: rows by table, and RRD files by instance or UUID; with
    `changed`, but the rows of the device's gone interface."""
    missing = {}
    for table, keys in before["tables"].items():
        gone = sorted(set(keys) - set(after["tables"].get(table, [])))
        if changed and table in INTERFACE_TABLES:
            gone = [k for k in gone if str(json.loads(k).get("if_index")) != GONE]
        if gone:
            missing[table] = gone
    for instance, file in before["files"].items():
        now = after["files"].get(instance)
        if now is None or now["uuid"] != file["uuid"]:
            missing.setdefault("rrd_file", []).append(instance)
    return missing


def measured(files, changed):
    """The RRD files a node goes on writing: with `changed`, but those of the gone interface."""
    return {i: f for i, f in files.items() if not (changed and i.split("/", 1)[-1] == GONE)}


def last_update(store, filename):
    """The time of the last update of an RRD file, through the store's rrdcached if it runs."""
    path = os.path.join(store, "rrdcached", "data", filename)
    socket = os.path.join(store, "rrdcached", "rrdcached.sock")
    args = ["rrdtool", "last", path]
    if os.path.exists(socket):
        args[2:2] = ["--daemon", f"unix:{socket}"]
    answer = subprocess.run(args, capture_output=True, text=True)
    return int(answer.stdout.strip()) if answer.returncode == 0 else None


def duplicates(hub, tables=("rrd_file",)):
    """The hub's log lines of a create of a row of `tables` it holds."""
    try:
        with open(hub.log, encoding="utf-8", errors="replace") as handle:
            return sum(1 for line in handle
                       if "Ignoring duplicate key" in line
                       and any(f"`{table}`" in line for table in tables))
    except FileNotFoundError:
        return 0


def changed_device(path):
    """Writes the sample data of php-mesh.py's device as it changed: the location moved, the
    alias of port 3 changed, and the last interface gone."""
    interface_tables = ("1.3.6.1.2.1.2.2.1.", "1.3.6.1.2.1.31.1.1.1.", "1.3.6.1.2.1.17.2.15.1.")
    lines = []
    for line in sampledata.records(clock=False):
        oid, tag, value = line.split("|", 2)
        if oid.startswith(interface_tables) and oid.rsplit(".", 1)[1] == GONE:
            continue
        if oid == "1.3.6.1.2.1.1.6.0":
            value = MOVED
        if oid == "1.3.6.1.2.1.31.1.1.1.18.3":
            value = ALIAS
        lines.append(f"{oid}|{tag}|{value}")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="ascii") as handle:
        handle.write("\n".join(lines) + "\n")


def change_the_device(bench, hub):
    """Replaces the simulator php-mesh.py started for its device by one of `bench` that answers
    as the device changed."""
    data = os.path.join(hub.work, "sim", "data")
    for pid in filter(str.isdigit, os.listdir("/proc")):
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as handle:
                words = handle.read().split(b"\0")
        except OSError:
            continue
        if any(w.endswith(b"snmpsim-command-responder") for w in words[:2]) and \
                f"--data-dir={data}".encode() in words:
            os.kill(int(pid), signal.SIGTERM)
    address, port = mesh.DEVICE_ADDRESS
    baseline.wait_for(lambda: not baseline.snmp_answers(address, port), 60,
                      "the simulator of php-mesh.py to stop")
    changed_device(os.path.join(bench.work, "sim", "data", "public.snmprec"))
    bench.simulators.append(bench.start_simulator("device", [f"{address}:{port}"]))


def stale(hub, first):
    """What the hub holds for the second node's target that the changed device no longer
    answers: a row of the gone interface, a location that did not move, and each column of a
    row that differs from the first node's row of the same key but for the varying ones."""
    found = []
    for table, column in hub_rows.TABLES.items():
        mine = hub_rows.rows(hub.db, table, column, TARGET, VARYING)
        theirs = {json.dumps({k: v for k, v in r.items() if "index" in k}, sort_keys=True): r
                  for r in hub_rows.rows(hub.db, table, column, first, VARYING)}
        for row in mine:
            key = json.dumps({k: v for k, v in row.items() if "index" in k}, sort_keys=True)
            if table in INTERFACE_TABLES and str(row.get("if_index")) == GONE:
                found.append(f"{table} {key}: the gone interface")
            elif key in theirs and theirs[key] != row:
                differs = sorted(c for c in row if row[c] != theirs[key].get(c))
                found.append(f"{table} {key}: {differs}")
    location = hub_rows.rows(hub.db, "snmp_system_info", "uuid", TARGET)
    if not location or location[0].get("system_location") != MOVED:
        found.append(f"snmp_system_info: the location {location[:1]}")
    return found


def wait(seconds, processes, what):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        for process, name in processes:
            if not baseline.alive(process, name):
                sys.exit(f"{name} stopped while {what}")
        time.sleep(5)


def start_second_edge(bench, hub):
    """The second PHP edge node: its metric store, its target in the hub's database, its
    certificate of the hub's CA, and a persisted connection to the hub's listener."""
    mesh.with_store(bench, ("snmp", "metrics"), NAME)
    node = bench.rpc("node.getUuid")
    address, port = mesh.DEVICE_ADDRESS
    hub.sql(f"INSERT INTO datanode (uuid, label, db_stream_position) VALUES "
            f"({mesh.hexuuid(node)}, '{NAME}', '0-0');"
            "INSERT INTO snmp_agent (agent_uuid, credential_uuid, datanode_uuid, lifecycle_uuid, "
            "environment_uuid, ip_address, ip_protocol, snmp_port, label) VALUES "
            f"({mesh.hexuuid(TARGET)}, {mesh.hexuuid(mesh.CREDENTIAL)}, {mesh.hexuuid(node)}, "
            f"0x{mesh.LIFECYCLE}, 0x{mesh.ENVIRONMENT}, {mesh.ip_hex(address)}, 'ipv4', {port}, "
            f"'device of {NAME}')")
    with open(os.environ["IMEDGE_MESH_CA"], encoding="ascii") as handle:
        ca_pem = handle.read()
    mesh.trust(bench, hub, ca_pem, EDGE_LISTENER)
    bench.rpc("node.connect", [hub.listener, True])
    return node


def switch(bench, hub, binary, workdir, change=False, named=False):
    """The runbook's switch of the PHP node of `bench` to the Rust node, with the device changed
    while neither node polls it where `change`; returns the Rust node's process and its
    configuration."""
    hub_uuid = hub.rpc("node.getUuid")
    baseline.log(f"the hub at {hub.listener}, the PHP node's connection, is {hub_uuid}")
    # The runbook's catch-up: the hub has read the PHP node's stream to its last position.
    node = bench.rpc("node.getUuid")
    redis = os.path.join(bench.home, "redis", "redis.sock")

    def caught_up():
        info = subprocess.run(["redis-cli", "-s", redis, "XINFO", "STREAM", f"db-stream-{node}"],
                              capture_output=True, text=True, check=True).stdout.split("\n")
        last = info[info.index("last-generated-id") + 1].strip()
        return hub.position(node)[0] == last

    baseline.wait_for(caught_up, 120, "the hub reading the PHP node's stream to its end")
    for socket in (os.path.join(bench.home, "redis", "redis.sock"),
                   os.path.join(bench.work, "metrics", "redis", "redis.sock")):
        subprocess.run(["redis-cli", "-s", socket, "SAVE"], check=True, capture_output=True)
    bench.stop_node()
    for path in (bench.home, os.path.join(bench.work, "metrics")):
        baseline.reap(path, grace=60)
    if change:
        change_the_device(bench, hub)
        baseline.log(f"the device at {mesh.DEVICE_ADDRESS} changed: {MOVED!r}, {ALIAS!r}, "
                     f"interface {GONE} gone")
    env_file = os.path.join(workdir, "imedge.env")
    with open(env_file, "w", encoding="ascii") as handle:
        handle.write(f"IMEDGE_SOCKET={bench.control}\n")
    config = os.path.join(workdir, "node.toml")
    # The runbook's step 6: the hub's position named as read at the hub, or read by the migration.
    if named:
        hub_position = ["--hub-position", hub.position(node)[0]]
    else:
        hub_position = ["--hub-mysql", "mariadb", "--hub-mysql-option=--no-defaults",
                        f"--hub-mysql-option=--socket={hub.db}",
                        f"--hub-mysql-option=--user={getpass.getuser()}"]
    migrated = subprocess.run(
        [binary, "migrate-php", "--home", bench.home, "--env-file", env_file,
         "--peer", f"{hub.listener}={hub_uuid}", "--output", config,
         *hub_position,
         # The harness's user and group stand in for the service user `imedge`, which gets
         # what the migration writes.
         "--owner", subprocess.run(["id", "-un"], capture_output=True, text=True,
                                   check=True).stdout.strip(),
         "--group", subprocess.run(["id", "-gn"], capture_output=True, text=True,
                                   check=True).stdout.strip()],
        capture_output=True, text=True)
    sys.stdout.write(migrated.stderr)
    sys.stdout.flush()
    if migrated.returncode != 0:
        sys.exit("the migration failed")
    node = bench.processes.start([binary, "run", "--config", config],
                                 os.path.join(workdir, "rust-node.log"))
    baseline.wait_for(lambda: baseline.alive(node, "the Rust node")
                      and os.path.exists(bench.control), 120, "the Rust node")
    return node, config, migrated.stderr


def rollback(bench, node, config):
    """The rollback script, with the package steps the Dev Container has no tools for stood in
    for: stopping the Rust node's process instead of its unit, and the harness's start of the
    PHP node instead of the PHP package's unit."""
    # The process stays a zombie of this script until it is reaped, so the wait reads its state.
    stop = (f"kill -TERM {node.pid}; while [ -e /proc/{node.pid} ] && ! grep -q '^State:.*Z' "
            f"/proc/{node.pid}/status; do sleep 0.2; done")
    # The rollback's own directory, mode 0700, with the list of the PHP node's packages that
    # step 5 records with rpm; the swap stands in for installing them. The harness runs as its
    # own user, so that user owns them in place of root.
    state = os.path.join(bench.work, "rollback")
    os.makedirs(state, mode=0o700, exist_ok=True)
    os.chmod(state, 0o700)
    packages = os.path.join(state, "php-packages")
    with open(packages, "w") as listing:
        listing.write("imedge-node\nimedge-feature-snmp\nimedge-feature-metrics\n")
    os.chmod(packages, 0o644)
    script = os.path.join(REPO, "packaging", "imedge-rollback-php.sh")
    # The socket unit of traps lies in the test's own root, which holds none, so the rollback
    # never moves the unit of the host.
    result = subprocess.run([script, "--config", config, "--home", bench.home,
                             "--state", state, "--owner", str(os.getuid()),
                             "--socket-unit", os.path.join(bench.work, "imedge-traps.socket"),
                             "--fetch", "true", "--stop", stop,
                             "--swap", "true", "--start", "true"],
                            capture_output=True, text=True)
    sys.stdout.write(result.stderr)
    sys.stdout.flush()
    if result.returncode != 0:
        sys.exit("the rollback script failed")
    node.wait(30)
    bench.processes.started = [p for p in bench.processes.started if p[0] is not node]
    for path in (bench.home, os.path.join(bench.work, "metrics")):
        baseline.reap(path, grace=60)
    bench.start_node()
    return result.stderr


def compare(binary, hub, first, second, stores, workdir):
    """Runs imedge-shadow-compare of the first PHP node against the Rust node."""
    args = [binary, "--php-node", first, "--rust-node", second, "--mysql", "mariadb",
            "--mysql-option", "--no-defaults", "--mysql-option", f"--socket={hub.db}",
            "--mysql-option", f"--user={getpass.getuser()}", "--period", "1800",
            "--markdown", os.path.join(workdir, "compare.md"),
            "--json", os.path.join(workdir, "compare.json")]
    for store_uuid, data in stores:
        args += ["--rrd", f"{store_uuid}={data}"]
    answer = subprocess.run(args, capture_output=True, text=True)
    return {"exit": answer.returncode, "stderr": answer.stderr.strip()[-2000:],
            "report": os.path.join(workdir, "compare.md")}


def store_uuid(store):
    with open(os.path.join(store, ".icinga-metrics", "metric-store.json"),
              encoding="utf-8") as handle:
        return json.load(handle)["uuid"]


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--workdir", default="/var/tmp/imedge-switch")
    parser.add_argument("--binary", help="the program imedge")
    parser.add_argument("--compare", help="the program imedge-shadow-compare")
    parser.add_argument("--php-wait", type=int, default=960)
    parser.add_argument("--rust-wait", type=int, default=960)
    parser.add_argument("--back-wait", type=int, default=300)
    parser.add_argument("--hub-position", action="store_true",
                        help="name the hub's position to the migration instead of having it "
                             "read the hub's database")
    parser.add_argument("--change", action="store_true",
                        help="change the device between the PHP node's stop and the Rust "
                             "node's start (ticket 37)")
    args = parser.parse_args()
    binary = args.binary
    if binary is None:
        subprocess.run(["cargo", "build", "-q", "-p", "imedge-node"], cwd=REPO, check=True)
        binary = os.path.join(REPO, "target", "debug", "imedge")
    if os.path.exists(args.workdir):
        if not os.path.exists(os.path.join(args.workdir, baseline.MARKER)):
            sys.exit(f"{args.workdir} exists and is not a working directory of the harness")
        shutil.rmtree(args.workdir)
    os.makedirs(args.workdir)
    open(os.path.join(args.workdir, baseline.MARKER), "w", encoding="ascii").close()
    hub = Hub()
    first = os.environ["IMEDGE_MESH_EDGE"]
    first_socket = os.environ["IMEDGE_MESH_EDGE_SOCKET"]
    bench = baseline.Bench(argparse.Namespace(walk=None, simulators=1),
                           os.path.join(args.workdir, "edge"))
    os.makedirs(bench.work)
    store = os.path.join(bench.work, "metrics")
    report, checks = {}, {}
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    try:
        hub_pid = hub.pid()
        second = start_second_edge(bench, hub)
        baseline.log(f"the second PHP edge node {second} polls {TARGET} for {args.php_wait} s")
        wait(args.php_wait, [(bench.node, "the second PHP edge node")], "PHP polled")
        before = snapshot(hub)
        files = {i: last_update(store, f["filename"]) for i, f in before["files"].items()}
        positions = {"first": hub.position(first), "second": hub.position(second)}
        duplicates_before = duplicates(hub)
        scenario_tables = tuple(hub_rows.TABLES)
        scenario_duplicates_before = duplicates(hub, scenario_tables)
        report["php"] = {"snapshot": before, "positions": positions}
        print(f"before the switch: {sum(len(k) for k in before['tables'].values())} rows, "
              f"{len(before['files'])} RRD files of {TARGET}", flush=True)

        node, config, migrated = switch(bench, hub, binary, args.workdir, args.change,
                                         args.hub_position)
        report["migration"] = migrated
        switched_at = time.time()
        wait(args.rust_wait, [(node, "the Rust node")], "Rust polled")
        after = snapshot(hub)
        kept = measured(before["files"], args.change)
        written = {i: last_update(store, f["filename"]) for i, f in kept.items()}
        now = {"first": hub.position(first), "second": hub.position(second)}
        checks["rust: the hub reads the Rust node's stream"] = (
            now["second"][1] == "" and position_ms(now["second"][0])
            > position_ms(positions["second"][0]))
        checks["rust: the first node keeps running PHP"] = (
            phpnode.ControlSocket(first_socket).request("node.getUuid") == first
            and now["first"][1] == ""
            and position_ms(now["first"][0]) > position_ms(positions["first"][0]))
        checks["rust: no row or RRD file lost"] = not lost(before, after, args.change)
        checks["rust: no create of a row of a scenario the hub holds"] = (
            duplicates(hub, scenario_tables) == scenario_duplicates_before)
        if args.change:
            report["stale"] = stale(hub, mesh.DEVICE)
            checks["rust: the hub holds the changed device's rows, none stale"] = (
                not report["stale"])
        checks["rust: no second RRD file of an instance"] = (
            after["file_rows"] == len(after["files"]))
        checks["rust: no create of an RRD file the hub holds"] = (
            duplicates(hub) == duplicates_before)
        checks["rust: the Rust node writes into the PHP node's RRD files"] = bool(written) and all(
            (written[i] or 0) > max(files[i] or 0, switched_at) - 60 for i in written)
        report["rust"] = {"snapshot": after, "positions": now,
                          "lost": lost(before, after, args.change),
                          "files_last_update": {"before": files, "after": written}}
        if args.compare:
            first_store = os.path.join(os.path.dirname(os.path.dirname(first_socket)),
                                       "metrics")
            report["compare"] = compare(
                args.compare, hub, first, second,
                [(store_uuid(first_store), os.path.join(first_store, "rrdcached", "data")),
                 (store_uuid(store), os.path.join(store, "rrdcached", "data"))], args.workdir)

        report["rollback"] = rollback(bench, node, config)
        back_at = time.time()
        wait(args.back_wait, [(bench.node, "the PHP node")], "PHP polled again")
        back = snapshot(hub)
        then = {"first": hub.position(first), "second": hub.position(second)}
        written_back = {i: last_update(store, f["filename"]) for i, f in kept.items()}
        checks["back: the PHP node runs again"] = bench.rpc("node.getUuid") == second
        checks["back: the hub reads the PHP node's stream"] = (
            then["second"][1] == "" and position_ms(then["second"][0])
            >= position_ms(now["second"][0]))
        checks["back: no row or RRD file lost"] = not lost(after, back)
        checks["back: the PHP node writes into its RRD files"] = all(
            (written_back[i] or 0) > back_at - 60 for i in written_back)
        checks["back: the hub is the same process, its streams without error"] = (
            hub_pid is not None and hub.pid() == hub_pid and then["first"][1] == "")
        report["back"] = {"snapshot": back, "positions": then, "lost": lost(after, back),
                          "files_last_update": written_back}
        report["checks"] = checks
        for name, ok in checks.items():
            print(f"{'ok' if ok else 'FAILED'}: {name}", flush=True)
        with open(os.path.join(args.workdir, "report.json"), "w", encoding="utf-8") as handle:
            json.dump(report, handle, indent=1)
        print(f"report: {os.path.join(args.workdir, 'report.json')}", flush=True)
        sys.exit(0 if all(checks.values()) else 1)
    finally:
        bench.processes.stop_all()
        for path in (bench.home, store):
            baseline.reap(path, grace=30)


if __name__ == "__main__":
    main()
