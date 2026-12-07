"""Compares the rows the PHP hub writes from the change stream of a Rust and of a PHP edge node.

    python3 crates/imedge-contract-tests/hub-rows.py [--workdir DIR] [--binary PATH] [--walk WALK]
        [--wait SECONDS] [--then WALK] [--then-wait SECONDS] [--hubs] [--hub-binary PATH]
        [--web]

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

Ticket 17 of the hub, criterion 1 (G-4), with `--hubs`: two hubs read the change stream of the
same Rust edge node, which polls the walks as above. The PHP hub reads it from the node's PHP-hub
adapter over the peer link; a Rust hub in MySQL mode, the program of `--hub-binary` (by default a
build with the Cargo feature `mysql`), reads it over the hub link, into a database of its own,
`imedge_rust`, beside the PHP hub's on the same server, with the PHP hub's schema. The script
assigns the Rust node its two targets in the PHP hub's database, which hands them to the node
under their UUIDs, and removes the rows an earlier run left for them there. It keeps the PHP
hub's rows of the two targets in a database `hub_rows_saved` first and puts them back at the end
(or at the start of the next run, after an interruption), so that the mesh stays as the plain
mode finds it. It issues the hub
link's certificates with openssl and gives the Rust node the section [hub-link].
After each phase it compares, for both targets of the Rust node, the rows of every table of the
section *Change stream entries* of `schema/php-hub/central-schema.md` in the two databases, the
node's UUID and its RRD files included, without the database's own timestamp, and checks that
neither hub stopped the node's stream. The PHP edge node's rows are not compared then; the first
wait must still reach the first poll of the Rust node's slowest scenario, physical-entities every
900 s, since every table must hold rows.

Criterion 7 of that ticket, with `--hubs --web`: after the comparison the script gives the Rust
hub's database the configuration an operator keeps there, the lifecycles, environments, and
credentials of the PHP hub's database and the Rust node's two targets in `snmp_agent`, and
serves Icinga Web 2 of `bench/icingaweb2.sh` (installed beforehand into `.scratch/icingaweb2`)
on that database. It requests over HTTP the views of the nodes, of the targets, and of each
target's inventory, and checks that each answers 200 with the rows the Rust hub wrote and
without an error. The module asks its node at the local socket for the nodes view; the hub
serves none before ticket 19, so the socket is the Rust edge node's.

It prints each table with the rows of both and exits 0 when they are equal. The working
directory, ports, and node of the script differ from those of `rust-node.py`, so both may run.

Verifies: API-mixed-operation-compatible, DAT-hub-optionally-on-php-mysql
Verifies: G-4, ARC-php-schema-in-shared-crate
"""

# Mirrors im-edge/snmp-feature@e264775: the credential and target format of
# snmp.setCredentials and snmp.setKnownTargets on the PHP node's control socket

import argparse
import getpass
import socket as socketlib
import importlib.util
import json
import os
import shutil
import signal
import subprocess
import sys
import time
import urllib.error
import urllib.request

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
# The credential `public`, the lifecycle, and the environment of `php-mesh.py`.
MESH_CREDENTIAL = "7c2e4a103b5d4e6f8a9b0c1d2e3f4a01"
MESH_LIFECYCLE = "d71539b650f25ccf804f2980b8d8217b"
MESH_ENVIRONMENT = "b8ac93707916500d8d5f49a769f51ad4"
# The database of the Rust hub in MySQL mode, beside the PHP hub's `imedge`.
RUST_DATABASE = "imedge_rust"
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


def config(workdir, hub, rust_hub=None):
    listener, hub_uuid = hub
    pki = os.path.join(workdir, "pki")
    link = ""
    if rust_hub is not None:
        nodes = os.path.join(workdir, "hub-pki", "nodes")
        link = f"""
[hub-link]
address = "{rust_hub}"
uuid = "{baseline.HUB_UUID}"
ca = "{os.path.join(workdir, 'hub-pki', 'ca.pem')}"
certificate = "{os.path.join(nodes, NODE + '.pem')}"
key = "{os.path.join(nodes, NODE + '.key')}"
"""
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
{link}"""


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


def mariadb(socket, statement, database="imedge"):
    result = subprocess.run(
        ["mariadb", "--no-defaults", "-S", socket, "-u", getpass.getuser(), "-N", "-B",
         database, "-e", statement], capture_output=True, text=True, check=True)
    return [line.split("\t") for line in result.stdout.splitlines()]


def rows(socket, table, column, target, left_out=(), where=None, database="imedge",
         kept=()):
    """The rows of `table` of `database` for `target`, each column by name, binary columns in
    hexadecimal, without `column` and the columns `left_out`, and without those of `LEFT_OUT`
    but `kept`; `where` replaces the condition on `column`."""
    columns = mariadb(socket, "SELECT column_name, data_type FROM information_schema.columns "
                      f"WHERE table_schema = '{database}' AND table_name = '{table}' "
                      "ORDER BY ordinal_position", database)
    names = [n for n, _ in columns
             if (n not in LEFT_OUT or n in kept) and n not in left_out
             and (where or n != column)]
    binary = {n for n, kind in columns if "binary" in kind or "blob" in kind}
    selected = ", ".join(f"HEX(`{n}`)" if n in binary else f"`{n}`" for n in names)
    condition = where or f"`{column}` = UNHEX('{target.replace('-', '')}')"
    found = mariadb(socket, f"SELECT {selected} FROM `{table}` WHERE {condition}", database)
    return sorted((dict(zip(names, row)) for row in found),
                  key=lambda row: json.dumps(row, sort_keys=True))


def rrd_rows(socket, target, database="imedge", whole=False):
    """The rows of the five tables of RRD files for `target`: its files, without their UUID and
    filename unless `whole`, and the sets and lists they name, with their archives and data
    sources."""
    left_out = () if whole else FILE_LEFT_OUT
    tables = {"rrd_file": rows(socket, "rrd_file", "device_uuid", target, left_out,
                               database=database, kept=LEFT_OUT if whole else ())}
    files = rows(socket, "rrd_file", "device_uuid", target, database=database)
    for table, (column, named_by) in DEFINITIONS.items():
        named = sorted({f[named_by] for f in files})
        where = (f"HEX(`{column}`) IN ({', '.join(repr(n) for n in named)})" if named
                 else "FALSE")
        tables[table] = rows(socket, table, column, target, where=where, database=database)
    return tables


def hub_tables(socket, target, database):
    """Every table of the change stream entries for `target` in `database`, as the hubs are
    compared: whole rows, the node's UUID and the files' UUIDs and names included."""
    tables = {table: rows(socket, table, column, target, database=database,
                          kept=("datanode_uuid",))
              for table, column in TABLES.items()}
    tables.update(rrd_rows(socket, target, database, whole=True))
    return tables


def start_rust_hub(bench, workdir, binary, socket):
    """Starts the Rust hub of `binary` in MySQL mode on the database `RUST_DATABASE` of the
    server at `socket`, which gets the schema and the version record of the PHP hub's database,
    and the certificates of the hub link for the Rust node. Returns the hub link's address."""
    user = getpass.getuser()
    dump = subprocess.run(["mariadb-dump", "--no-defaults", "-S", socket, "-u", user,
                           "--no-data", "--skip-comments", "imedge"],
                          capture_output=True, text=True, check=True).stdout
    mariadb(socket, f"DROP DATABASE IF EXISTS {RUST_DATABASE}; CREATE DATABASE {RUST_DATABASE} "
            "CHARACTER SET utf8mb4 COLLATE utf8mb4_bin")
    subprocess.run(["mariadb", "--no-defaults", "-S", socket, "-u", user, RUST_DATABASE],
                   input=dump, text=True, check=True)
    mariadb(socket, f"INSERT INTO {RUST_DATABASE}.schema_migration "
            "SELECT * FROM imedge.schema_migration")
    state = os.path.join(workdir, "hub-state")
    baseline.hub_pki(os.path.join(workdir, "hub-pki"), [NODE], state)
    with socketlib.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        address = f"127.0.0.1:{probe.getsockname()[1]}"
    path = os.path.join(workdir, "hub.toml")
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(f'[node]\nuuid = "{baseline.HUB_UUID}"\nname = "hub-rows-rust-hub"\n'
                     f'role = "hub"\n[hub]\nstate_directory = "{state}"\n'
                     f'admin_socket = "{os.path.join(workdir, "hub-admin.sock")}"\n'
                     f'[hub-link]\nlisten = "{address}"\n'
                     f'[store]\nbackend = "mysql"\n[store.mysql]\nsocket = "{socket}"\n'
                     f'database = "{RUST_DATABASE}"\nuser = "{user}"\n')
    hub = bench.processes.start([binary, "run", "--config", path],
                                os.path.join(workdir, "hub.log"))
    host, port = address.rsplit(":", 1)

    def listening():
        baseline.alive(hub, "the Rust hub")
        try:
            socketlib.create_connection((host, int(port)), timeout=1).close()
            return True
        except OSError:
            return False
    baseline.wait_for(listening, 60, "the hub link of the Rust hub")
    return hub, address


def compare_hubs(socket, walk):
    """The tables of both targets of the Rust node in the PHP hub's database and the Rust
    hub's, each printed, and whether all are equal and hold rows."""
    tables, equal = {}, True
    for target in (RUST_TARGET, SECOND_TARGET):
        php = hub_tables(socket, target, "imedge")
        rust = hub_tables(socket, target, RUST_DATABASE)
        for table in php:
            same = php[table] == rust[table]
            tables[f"{target} {table}"] = {"php hub": php[table], "rust hub": rust[table],
                                           "equal": same}
            equal = equal and same and bool(php[table])
            print(f"{walk}: {target} {table}: {len(php[table])} rows of the PHP hub, "
                  f"{len(rust[table])} of the Rust hub, {'equal' if same else 'DIFFERENT'}",
                  flush=True)
    return tables, equal


# The views of Icinga Web 2 the script requests, each with the texts it must show: the Rust
# node's name, the targets' labels, their system name and location, the interface that is up
# (the view shows those alone by default), and rows of their entities and sensors.
WEB_PORT = 26680
WEB_ERRORS = ('class="autofocus error-message"', "gipfl-widget-hint error", "Fatal error",
              "Uncaught", "Warning: ", "Notice: ", "Deprecated: ")


def web_views():
    targets = (RUST_TARGET, SECOND_TARGET)
    views = [("imedge/nodes", ["hub-rows-rust"]),
             ("imedge/snmp/devices", [f"hub-rows {DEVICE_ADDRESS}", f"hub-rows {SECOND_ADDRESS}"])]
    for target in targets:
        views += [(f"imedge/snmp/device?uuid={target}", ["sw-access-01", "Zürich, Rack 5/1"]),
                  (f"imedge/snmp/snmp-interfaces?uuid={target}", ["Loopback"]),
                  (f"imedge/snmp/snmp-entities?uuid={target}", ["Chassis", "PSU 1"]),
                  (f"imedge/snmp/snmp-sensors?uuid={target}", ["Temperature sensor", "41 C"])]
    return views


# The database that keeps the rows of the PHP hub's database `--hubs` changes, until the end of
# the run puts them back.
SAVED_DATABASE = "hub_rows_saved"


def touched_tables():
    """The tables of the PHP hub's database `--hubs` changes, each with its column of the
    target: the inventory of the Rust node's two targets and their rows of `snmp_agent`."""
    return {**TABLES, "rrd_file": "device_uuid", "snmp_agent": "agent_uuid"}


def targets_condition(column):
    return " OR ".join(f"`{column}` = UNHEX('{t.replace('-', '')}')"
                       for t in (RUST_TARGET, SECOND_TARGET))


def save_the_mesh_rows(socket):
    """Keeps the PHP hub's rows of the Rust node's two targets in `SAVED_DATABASE`, so that the
    end of the run puts them back; a copy an interrupted run left is put back first."""
    if mariadb(socket, f"SHOW DATABASES LIKE '{SAVED_DATABASE}'"):
        restore_the_mesh_rows(socket)
    mariadb(socket, f"CREATE DATABASE {SAVED_DATABASE}")
    for table, column in touched_tables().items():
        mariadb(socket, f"CREATE TABLE {SAVED_DATABASE}.`{table}` AS SELECT * FROM `{table}` "
                f"WHERE {targets_condition(column)}")


def restore_the_mesh_rows(socket):
    """Puts back the rows `save_the_mesh_rows` kept, in place of those the run left for the
    two targets, and drops the copy."""
    statements = ["SET FOREIGN_KEY_CHECKS = 0"]
    for table, column in touched_tables().items():
        statements += [f"DELETE FROM `{table}` WHERE {targets_condition(column)}",
                       f"INSERT INTO `{table}` SELECT * FROM {SAVED_DATABASE}.`{table}`"]
    statements += ["SET FOREIGN_KEY_CHECKS = 1", f"DROP DATABASE {SAVED_DATABASE}"]
    mariadb(socket, "; ".join(statements))


def assign_the_targets(socket):
    """Assigns the Rust node its two targets in the PHP hub's database, with the credential
    `public` of `php-mesh.py`: the PHP hub hands a node it links to the targets its database
    assigns it, and those replace the targets of [bench] with their UUIDs (`rust-node.py`)."""
    for target, address in ((RUST_TARGET, DEVICE_ADDRESS), (SECOND_TARGET, SECOND_ADDRESS)):
        host, port = address.rsplit(":", 1)
        # The rows of an earlier run go; the Rust hub's database starts empty.
        for table, column in {**TABLES, "rrd_file": "device_uuid"}.items():
            mariadb(socket, f"DELETE FROM `{table}` WHERE `{column}` = "
                    f"UNHEX('{target.replace('-', '')}')")
        mariadb(socket, "REPLACE INTO snmp_agent (agent_uuid, credential_uuid, datanode_uuid, "
                "lifecycle_uuid, environment_uuid, ip_address, ip_protocol, snmp_port, label) "
                f"VALUES (UNHEX('{target.replace('-', '')}'), UNHEX('{MESH_CREDENTIAL}'), "
                f"UNHEX('{NODE.replace('-', '')}'), UNHEX('{MESH_LIFECYCLE}'), "
                f"UNHEX('{MESH_ENVIRONMENT}'), INET6_ATON('{host}'), 'ipv4', {port}, "
                f"'hub-rows {address}')")


def configure_rust_hub_database(socket):
    """Gives the Rust hub's database what the operator keeps there and the module reads beside
    the inventory: the lifecycles, environments, and credentials of the PHP hub's database, and
    the Rust node's two targets. The Rust hub writes none of these rows; it reads them to hand the
    node its assignment, which the node leaves unapplied while it follows the PHP hub."""
    for table in ("system_lifecycle", "system_environment", "snmp_credential"):
        mariadb(socket, f"INSERT IGNORE INTO {RUST_DATABASE}.{table} SELECT * FROM imedge.{table}")
    mariadb(socket, f"REPLACE INTO {RUST_DATABASE}.snmp_agent SELECT * FROM imedge.snmp_agent "
            f"WHERE datanode_uuid = UNHEX('{NODE.replace('-', '')}')")


def drive_icinga_web(bench, workdir, socket):
    """Serves Icinga Web 2 on the Rust hub's database and requests its views over HTTP; returns
    each view with its status, the texts it lacks, and the errors it shows."""
    configure_rust_hub_database(socket)
    web = os.path.join(REPO, ".scratch", "icingaweb2")
    if not os.path.exists(os.path.join(web, "stop-loop.php")):
        sys.exit(f"Icinga Web 2 is not installed: bash bench/icingaweb2.sh install {web}")
    shutil.rmtree(os.path.join(web, "etc-rusthub"), ignore_errors=True)
    bench.processes.start(
        ["bash", os.path.join(REPO, "bench", "icingaweb2.sh"), "serve", web, "rusthub",
         str(WEB_PORT), os.path.join(workdir, "node.sock"), socket],
        os.path.join(workdir, "icingaweb2.log"),
        env=dict(os.environ, IMEDGE_DATABASE=RUST_DATABASE))

    def page(path):
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{WEB_PORT}/{path}", timeout=30) as r:
                return r.status, r.read().decode("utf-8", "replace")
        except urllib.error.HTTPError as error:
            return error.code, error.read().decode("utf-8", "replace")
        except OSError:
            return None, ""
    baseline.wait_for(lambda: page("authentication/login")[0] is not None, 60, "Icinga Web 2")
    shown = {}
    for path, texts in web_views():
        status, body = page(path)
        shown[path] = {"status": status, "missing": [t for t in texts if t not in body],
                       "errors": [e for e in WEB_ERRORS if e in body]}
        with open(os.path.join(workdir, "web-" + path.replace("/", "_").replace("?", "_")
                               + ".html"), "w", encoding="utf-8") as handle:
            handle.write(body)
        print(f"Icinga Web 2, {path}: {shown[path]}", flush=True)
    return shown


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
    parser.add_argument("--hubs", action="store_true",
                        help="compare the rows of the PHP hub and of a Rust hub in MySQL mode")
    parser.add_argument("--hub-binary", help="an imedge-hub built with the Cargo feature mysql")
    parser.add_argument("--web", action="store_true",
                        help="with --hubs: drive Icinga Web 2 on the Rust hub's database")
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
    hub_binary = args.hub_binary
    if args.hubs and hub_binary is None:
        subprocess.run(["cargo", "build", "-q", "-p", "imedge-hub", "--features", "mysql"],
                       cwd=REPO, check=True)
        hub_binary = os.path.join(REPO, "target", "debug", "imedge-hub")
    if os.path.exists(args.workdir):
        if not os.path.exists(os.path.join(args.workdir, baseline.MARKER)):
            sys.exit(f"{args.workdir} exists and is not a working directory of the harness")
        shutil.rmtree(args.workdir)
    os.makedirs(args.workdir)
    open(os.path.join(args.workdir, baseline.MARKER), "w", encoding="ascii").close()
    rust_target = RUST_TARGET

    bench = baseline.Bench(argparse.Namespace(walk=args.walk, simulators=1), args.workdir)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    saved = False
    try:
        bench.start_simulators([DEVICE_ADDRESS, SECOND_ADDRESS])
        rust_hub = None
        if args.hubs:
            save_the_mesh_rows(args.db_socket)
            saved = True
            assign_the_targets(args.db_socket)
            rust_hub, address = start_rust_hub(bench, args.workdir, hub_binary, args.db_socket)
        else:
            feed_the_php_edge()
        path = os.path.join(args.workdir, "node.toml")
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(config(args.workdir, hub, address if args.hubs else None))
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
                if rust_hub is not None and not baseline.alive(rust_hub, "the Rust hub"):
                    sys.exit("the Rust hub stopped")
                time.sleep(5)
            if args.hubs:
                tables, same = compare_hubs(args.db_socket, walk)
                equal = equal and same
                if before is not None:
                    changed = tables != before
                    print(f"{walk}: the rows {'changed' if changed else 'DID NOT CHANGE'}",
                          flush=True)
                    equal = equal and changed
                before = tables
                report[walk] = tables
                continue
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
        if args.hubs:
            stopped = [mariadb(args.db_socket, "SELECT COUNT(*) FROM datanode WHERE uuid = "
                               f"UNHEX('{NODE.replace('-', '')}') AND db_stream_error IS NULL",
                               database)[0][0] for database in ("imedge", RUST_DATABASE)]
            print(f"the Rust node's stream flows at the PHP hub: {stopped[0] == '1'}, at the "
                  f"Rust hub: {stopped[1] == '1'}", flush=True)
            report["flowing"] = {"php hub": stopped[0] == "1", "rust hub": stopped[1] == "1"}
            equal = equal and stopped == ["1", "1"]
            if args.web:
                shown = drive_icinga_web(bench, args.workdir, args.db_socket)
                report["icinga web 2"] = shown
                equal = equal and all(v["status"] == 200 and not v["missing"] and not v["errors"]
                                      for v in shown.values())
            with open(os.path.join(args.workdir, "report.json"), "w", encoding="utf-8") as out:
                json.dump(report, out, indent=1, ensure_ascii=False)
            print(f"report: {os.path.join(args.workdir, 'report.json')}")
            sys.exit(0 if equal else 1)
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
        if saved:
            # The PHP hub writes what it copied of the node's stream before the node stopped.
            time.sleep(15)
            restore_the_mesh_rows(args.db_socket)
            print("the PHP hub's rows of the Rust node's targets are put back", flush=True)


if __name__ == "__main__":
    main()
