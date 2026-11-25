"""Compares the rows the PHP hub writes from the change stream of a Rust and of a PHP edge node.

    python3 crates/imedge-contract-tests/hub-rows.py [--workdir DIR] [--binary PATH] [--walk WALK]
        [--wait SECONDS] [--then WALK] [--then-wait SECONDS]

Ticket 11, criterion 3: the PHP hub of `php-mesh.py`, with its MariaDB, reads the change stream
of its PHP edge node and of a Rust edge node that both poll the same recorded walk, and its
database must hold the same rows for both. The script needs `php-mesh.py` running and its
`IMEDGE_MESH_*` variables exported.

- snmpsim serves the walk (by default the synthetic switch of the golden files).
- The PHP edge node gets a credential and one target of the walk on its control socket, as the
  golden files' harness hands them, under the UUID `PHP_TARGET`.
- A Rust edge node, a build with the Cargo feature `bench`, joins the hub as `rust-node.py
  --mesh` does and polls the walk through its section [bench], whose `uuids` give its target the
  UUID `RUST_TARGET`, as a hub would; the node sends the hub no record of a target without one.
- After `--wait` seconds, by default long enough for the slowest scenario of the PHP scheduler,
  it reads from the hub's database the rows of every table the PHP-hub adapter writes, for each
  target, with the target's and the node's UUID and the database's own timestamp left out, and
  compares them.
- Then snmpsim serves the walk of `--then` (by default the changed switch of the golden files,
  in which an interface goes down and another disappears) for `--then-wait` seconds, and the rows
  are compared again, so that the hub has applied the updates and deletes of both nodes.

Ticket 31: the RRD files of both nodes' metric stores are compared too. The rows of `rrd_file`
of each target are compared without the file's UUID and filename, which the PHP node draws at
random and the Rust node derives, and without the metric store, which is each node's own;
the rows of `rrd_archive_set`, `rrd_archive`, `rrd_datasource_list`, and `rrd_datasource` that
those files name are compared whole, as nodes share them. The Rust node also polls a second
target of its own at another address of the same walk, so that it reports the files of two
targets in one batch: the hub must hold the same files for it as for the first, and must have
stopped no node's change stream. After the comparison a graph of the Rust node's first file is
requested through the hub's control socket, targeted at the Rust node's metric store, as Icinga
Web 2 beside the hub requests one, and it must come back as an SVG.

It prints each table with the rows of both and exits 0 when they are equal. The working
directory, ports, and node of the script differ from those of `rust-node.py`, so both may run.

Verifies: API-mixed-operation-compatible
"""

# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the credential and target format of
# snmp.setCredentials and snmp.setKnownTargets on the PHP node's control socket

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

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, "bench"))

import baseline  # noqa: E402
import phpnode  # noqa: E402

NODE = "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f42"
STORE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e1b"
CREDENTIAL = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e11"
PHP_TARGET = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e12"
RUST_TARGET = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e13"
DEVICE_ADDRESS = "127.0.0.1:26201"
# A second target of the Rust node alone, at a second address of the same walk, so that the
# node reports the files of two targets in one batch (the re-review of ticket 31).
SECOND_TARGET = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e14"
SECOND_ADDRESS = "127.0.0.1:26202"
WALKS = os.path.join(REPO, "crates", "imedge-domain", "tests", "golden", "walks")
# The tables the PHP-hub adapter writes, each with the column that names the target.
TABLES = {
    "snmp_target_health": "uuid",
    "snmp_system_info": "uuid",
    "snmp_interface_config": "system_uuid",
    "snmp_interface_status": "system_uuid",
    "inventory_physical_entity": "device_uuid",
    "inventory_physical_entity_sensor": "device_uuid",
    "inventory_entity_ifmap": "device_uuid",
}
# Columns that differ by nature: the node that polled, and the database's own timestamp.
LEFT_OUT = ("datanode_uuid", "last_update")
# The columns of an RRD file that the PHP node draws at random and the Rust node derives, and
# the metric store, which is each node's own.
FILE_LEFT_OUT = ("uuid", "filename", "metric_store_uuid")
# The tables of the definitions a file names, each with its column that holds the UUID of the
# set or list, and the column of `rrd_file` that names it.
DEFINITIONS = {
    "rrd_archive_set": ("uuid", "rrd_archive_set_checksum"),
    "rrd_archive": ("rrd_archive_set_uuid", "rrd_archive_set_checksum"),
    "rrd_datasource_list": ("uuid", "rrd_datasource_list_checksum"),
    "rrd_datasource": ("datasource_list_uuid", "rrd_datasource_list_checksum"),
}


def rust_node():
    """The module rust-node.py, whose name is no identifier."""
    spec = importlib.util.spec_from_file_location("rust_node", os.path.join(HERE, "rust-node.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def config(workdir, hub):
    listener, hub_uuid = hub
    pki = os.path.join(workdir, "pki")
    return f"""[node]
uuid = "{NODE}"
name = "hub-rows-rust"
role = "edge"
socket = "{os.path.join(workdir, 'node.sock')}"
state = "{os.path.join(workdir, 'state.redb')}"
connections = ["{listener}"]

[mesh]
ca = "{pki}/ca.pem"
certificate = "{pki}/node.pem"
key = "{pki}/node.key"

[mesh.peers]
"{listener}" = "{hub_uuid}"

[metric-stores."{os.path.join(workdir, 'metrics')}"]
name = "snmp"
uuid = "{STORE}"

[bench]
community = "public"
targets = ["{DEVICE_ADDRESS}", "{SECOND_ADDRESS}"]
uuids = {{ "{DEVICE_ADDRESS}" = "{RUST_TARGET}", "{SECOND_ADDRESS}" = "{SECOND_TARGET}" }}
"""


def php_edge(method, params):
    client = phpnode.ControlSocket(os.environ["IMEDGE_MESH_EDGE_SOCKET"])
    try:
        return client.request(method, params)
    finally:
        client.close()


def feed_the_php_edge():
    """Hands the PHP edge node the credential and the target, as the hub would."""
    php_edge("snmp.setCredentials", [[{
        "credential_uuid": CREDENTIAL, "credential_name": "public", "snmp_version": "2c",
        "security_name": "public", "security_level": "noAuthNoPriv"}]])
    targets = {PHP_TARGET: {"identifier": PHP_TARGET, "address": DEVICE_ADDRESS,
                            "credentialUuid": CREDENTIAL}}
    baseline.retry_while_no_credential(
        lambda: php_edge("snmp.setKnownTargets", [targets]), "snmp.setKnownTargets")


def mariadb(socket, statement):
    result = subprocess.run(
        ["mariadb", "--no-defaults", "-S", socket, "-u", getpass.getuser(), "-N", "-B",
         "imedge", "-e", statement], capture_output=True, text=True, check=True)
    return [line.split("\t") for line in result.stdout.splitlines()]


def rows(socket, table, column, target, left_out=(), where=None):
    """The rows of `table` for `target`, each column by name, binary columns in hexadecimal,
    without `column` and the columns `left_out`; `where` replaces the condition on `column`."""
    columns = mariadb(socket, "SELECT column_name, data_type FROM information_schema.columns "
                      f"WHERE table_schema = 'imedge' AND table_name = '{table}' "
                      "ORDER BY ordinal_position")
    names = [n for n, _ in columns
             if n not in LEFT_OUT and n not in left_out and (where or n != column)]
    binary = {n for n, kind in columns if "binary" in kind or "blob" in kind}
    selected = ", ".join(f"HEX(`{n}`)" if n in binary else f"`{n}`" for n in names)
    condition = where or f"`{column}` = UNHEX('{target.replace('-', '')}')"
    found = mariadb(socket, f"SELECT {selected} FROM `{table}` WHERE {condition}")
    return sorted((dict(zip(names, row)) for row in found),
                  key=lambda row: json.dumps(row, sort_keys=True))


def rrd_rows(socket, target):
    """The rows of the five tables of RRD files for `target`: its files without their UUID and
    filename, and the sets and lists they name, with their archives and data sources."""
    tables = {"rrd_file": rows(socket, "rrd_file", "device_uuid", target, FILE_LEFT_OUT)}
    files = rows(socket, "rrd_file", "device_uuid", target)
    for table, (column, named_by) in DEFINITIONS.items():
        named = sorted({f[named_by] for f in files})
        where = (f"HEX(`{column}`) IN ({', '.join(repr(n) for n in named)})" if named
                 else "FALSE")
        tables[table] = rows(socket, table, column, target, where=where)
    return tables


def graph_through_the_hub(socket, binary):
    """Requests a graph of the Rust node's first RRD file through the hub, as Icinga Web 2
    beside the hub does: `rrd.graph` on the hub's control socket, targeted at the Rust node's
    metric store. Returns the answer's format, or the error."""
    found = mariadb(socket, "SELECT f.filename, d.datasource_name_rrd FROM rrd_file f "
                    "JOIN rrd_datasource d ON d.datasource_list_uuid = "
                    "f.rrd_datasource_list_checksum AND d.datasource_index = 1 "
                    f"WHERE f.device_uuid = UNHEX('{RUST_TARGET.replace('-', '')}') "
                    "ORDER BY f.measurement_name, f.instance LIMIT 1")
    if not found:
        return "no file of the Rust node at the hub"
    filename, ds = found[0]
    now = int(time.time())
    params = {"command": f"graphv - --start {now - 600} --end {now} --imgformat SVG "
                         f"--width 200 --height 80 DEF:a={filename}:{ds}:AVERAGE "
                         "LINE1:a#1f77b4", "format": "SVG"}
    answer = subprocess.run([binary, "rpc", "--socket", os.environ["IMEDGE_MESH_HUB_SOCKET"],
                             "--target", STORE, "--command", "rrd.graph",
                             "--params", json.dumps(params)],
                            capture_output=True, text=True, check=False)
    if answer.returncode != 0:
        return answer.stderr.strip() or answer.stdout.strip()
    return json.loads(answer.stdout).get("format")


def serve(bench, walk):
    """Has snmpsim serve `walk` instead of the walk it served."""
    for process in bench.simulators:
        bench.processes.stop(process)
    bench.processes.started = [p for p in bench.processes.started
                               if p[0] not in bench.simulators]
    bench.simulators = []
    bench.args.walk = walk
    shutil.rmtree(os.path.join(bench.work, "sim"), ignore_errors=True)
    bench.start_simulators([DEVICE_ADDRESS, SECOND_ADDRESS])


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--workdir", default="/var/tmp/imedge-hub-rows")
    parser.add_argument("--binary", help="an imedge built with the Cargo feature bench")
    parser.add_argument("--walk", default=os.path.join(WALKS, "switch.snmprec"))
    parser.add_argument("--wait", type=int, default=960,
                        help="seconds both nodes poll before the rows are compared")
    parser.add_argument("--then", default=os.path.join(WALKS, "switch-changed.snmprec"),
                        help="the walk both nodes poll next; 'none' for no second phase")
    parser.add_argument("--then-wait", type=int, default=660,
                        help="seconds both nodes poll it before the rows are compared again")
    parser.add_argument("--db-socket", default=os.path.join(
        os.path.dirname(os.path.dirname(os.environ.get("IMEDGE_MESH_HUB_SOCKET", "/x/x"))),
        "mysql.sock"))
    args = parser.parse_args()
    hub = (os.environ["IMEDGE_MESH_LISTENER"], os.environ["IMEDGE_MESH_HUB"])
    binary = args.binary
    if binary is None:
        subprocess.run(["cargo", "build", "-q", "-p", "imedge-node", "--features", "bench"],
                       cwd=REPO, check=True)
        binary = os.path.join(REPO, "target", "debug", "imedge")
    if os.path.exists(args.workdir):
        if not os.path.exists(os.path.join(args.workdir, baseline.MARKER)):
            sys.exit(f"{args.workdir} exists and is not a working directory of the harness")
        shutil.rmtree(args.workdir)
    os.makedirs(args.workdir)
    open(os.path.join(args.workdir, baseline.MARKER), "w", encoding="ascii").close()
    rust_target = RUST_TARGET

    bench = baseline.Bench(argparse.Namespace(walk=args.walk, simulators=1), args.workdir)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    try:
        bench.start_simulators([DEVICE_ADDRESS, SECOND_ADDRESS])
        feed_the_php_edge()
        path = os.path.join(args.workdir, "node.toml")
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(config(args.workdir, hub))
        rust_node().join_the_hub(binary, path)
        node = bench.processes.start([binary, "run", "--config", path],
                                     os.path.join(args.workdir, "node.log"))
        baseline.log(f"both nodes poll {os.path.basename(args.walk)} for {args.wait} s: "
                     f"the PHP node as {PHP_TARGET}, the Rust node as {rust_target}")
        phases = [(os.path.basename(args.walk), args.wait)]
        if args.then != "none":
            phases.append((os.path.basename(args.then), args.then_wait))
        report, equal, before = {}, True, None
        for index, (walk, seconds) in enumerate(phases):
            if index > 0:
                serve(bench, args.then)
                baseline.log(f"both nodes poll {walk} for {seconds} s")
            deadline = time.monotonic() + seconds
            while time.monotonic() < deadline:
                if not baseline.alive(node, "the Rust node"):
                    sys.exit("the Rust node stopped")
                time.sleep(5)
            tables = {}
            compared = [(table, rows(args.db_socket, table, column, PHP_TARGET),
                         rows(args.db_socket, table, column, rust_target))
                        for table, column in TABLES.items()]
            php_files = rrd_rows(args.db_socket, PHP_TARGET)
            rust_files = rrd_rows(args.db_socket, rust_target)
            compared += [(table, php_files[table], rust_files[table]) for table in php_files]
            for table, php, rust in compared:
                tables[table] = {"php": php, "rust": rust, "equal": php == rust}
                equal = equal and php == rust and bool(php)
                print(f"{walk}: {table}: {len(php)} rows of the PHP node, {len(rust)} of the "
                      f"Rust node, {'equal' if php == rust else 'DIFFERENT'}", flush=True)
            if before is not None:
                changed = tables != before
                print(f"{walk}: the rows {'changed' if changed else 'DID NOT CHANGE'}",
                      flush=True)
                equal = equal and changed
            before = tables
            report[walk] = tables
        second = rows(args.db_socket, "rrd_file", "device_uuid", SECOND_TARGET, FILE_LEFT_OUT)
        rust = report[os.path.basename(args.then if args.then != "none" else args.walk)]
        same = second == rust["rrd_file"]["rust"]
        print(f"the Rust node's second target: {len(second)} files at the hub, "
              f"{'as its first' if same else 'NOT AS ITS FIRST'}", flush=True)
        stopped = mariadb(args.db_socket, "SELECT COUNT(*) FROM datanode "
                          "WHERE db_stream_error IS NOT NULL")[0][0]
        print(f"nodes whose change stream the hub stopped: {stopped}", flush=True)
        report["second"] = {"files": len(second), "same": same, "stopped": stopped}
        equal = equal and same and bool(second) and stopped == "0"
        graph = graph_through_the_hub(args.db_socket, binary)
        print(f"a graph of the Rust node's file through the hub: {graph}", flush=True)
        report["graph"] = graph
        equal = equal and graph == "svg"
        with open(os.path.join(args.workdir, "report.json"), "w", encoding="utf-8") as handle:
            json.dump(report, handle, indent=1, ensure_ascii=False)
        print(f"report: {os.path.join(args.workdir, 'report.json')}")
        sys.exit(0 if equal else 1)
    finally:
        bench.processes.stop_all()
        baseline.reap(args.workdir, grace=10)


if __name__ == "__main__":
    main()
