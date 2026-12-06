"""Follows the README's runbook of the hub's shadow operation, MySQL mode, in the Dev Container.

    python3 crates/imedge-contract-tests/shadow-hub.py [--workdir DIR] [--binary PATH]
        [--hub-binary PATH] [--poll SECONDS] [--settle SECONDS]
        [--keep]

For the Dev Container alone: the script changes the schema of the PHP hub's database. Around each
comparison it adds the column `snmp_credential.tenant_uuid`, which `php-mesh.py` drops for the PHP
hub's snmp feature and which the comparison reads at version 15, by `ALTER TABLE`, and drops it
again; it also writes and removes rows of its own there. Never point it at a PHP hub in
production.

Ticket 21 of the hub, criterion 14. The PHP hub of `php-mesh.py`, with its MariaDB, is the
production hub; the script needs it running and its `IMEDGE_MESH_*` variables exported. It follows
the runbook "Shadow operation of the hub" step by step, as an operator would on a hub host, with
the paths of its working directory in place of `/etc/imedge-hub` and `/var/lib/imedge-hub`, and
with the processes in place of the units, since the Dev Container runs no systemd:

Set up:

1. a Rust edge node, the program of `--binary`, joins the PHP hub over `[mesh.peers]` as
   `rust-node.py --mesh` does and follows it; the PHP hub's database assigns it two targets of a
   recorded walk, which snmpsim of this script serves;
2. the PHP hub's database `imedge` is copied from one consistent snapshot into `imedge_shadow`
   on the same server, by `mariadb-dump --single-transaction`, while the PHP hub runs on;
3. and 4. the Rust hub's `hub.toml`, with a UUID of its own, `[hub-link] listen`, MySQL mode on
   the copy, no `[hub] socket`, no `[icinga.api]`; and `php.toml`, whose `[store.mysql]` names
   the PHP hub's database;
5. a minute after the copy, once the PHP hub's record in the copy is stale,
6. the Rust hub of `--hub-binary`, a build with the Cargo feature `mysql`, starts; it must remove
   that record;
7. the edge node enrolls at the Rust hub with a token of `imedge-hub enrollment issue`, and
   starts with its new `[hub-link]`.

Check: the edge node follows the PHP hub (`node.getHubSettings`); each hub reads the node's stream
without error and holds rows of both targets; the Rust hub binds no socket but its admin socket
and so no `/run/imedge/node.sock`; `imedge-hub compare` reports no difference of G-4 once both hubs
read the stream to the same position. The comparison names the edge node by `--node`, since the PHP
edge node of `php-mesh.py` is linked to the PHP hub alone, and `--php-store` a metric store the PHP
hub of `php-mesh.py` holds no file of, since it receives no performance data of Icinga. A run
reads both hubs again while they stand at different positions, for up to its `--catch-up`; the
script runs the comparison again every 20 s while a run still ends at different positions, for
at most `--settle` seconds, and at the same position a difference fails. The script records each
run that ended at different positions in `report.json`. Before it starts, the script removes the
rows of an earlier run from the PHP hub's database and the PHP hub's copy of the node's stream
from its Redis, which the PHP hub would otherwise write into its database anew
(`docs/backlog/php-hub-writes-its-redis-copy-of-a-stream-anew-after-a-reset.md`); a target
written into the PHP hub's database after the copy, as Icinga Web 2 writes one, in a lifecycle
that neither monitors nor discovers it, is reported as configuration drift alone; each run keeps
its report.

Take the copy again: the Rust hub stops, the copy is taken again, a minute later the hub starts
on it, and the comparison reports neither the drift nor a difference.

Stop: the hub stops, the edge node's `[hub-link]` goes and the node restarts, still followed by
the PHP hub, which reads its stream on; the copy is dropped.

At the end the script stops every process it started and removes from the PHP hub's database the
rows it wrote there: its node and its targets, the target of the drift among them, with their
inventory.
It writes `report.json` into the working directory and exits 0 when every step holds.

Verifies: DAT-hub-optionally-on-php-mysql, API-hub-node-protocol, API-mysql-hub-serves-local-socket
"""

import argparse
import getpass
import glob
import importlib.util
import json
import os
import shutil
import signal
import socket as socketlib
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, "bench"))

import baseline  # noqa: E402

NODE = "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f43"
STORE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e2b"
TARGETS = {"5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e22": "127.0.0.1:26221",
           "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e23": "127.0.0.1:26222"}
# The Rust hub's own UUID, not the PHP hub's: an edge node tells its two hubs apart by them.
SHADOW_HUB = "0b5e7a1d-6c2f-4a8e-9d3b-1f4e5a6b7c21"
# The target Icinga Web 2 writes into the PHP hub's database after the copy, in the lifecycle
# "Retirement" of `php-mesh.py`, which neither monitors nor discovers it, so that no node polls it
# and no hub writes a row of it.
DRIFT_TARGET = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e2c"
DRIFT_ADDRESS = "127.0.0.1:26229"
RETIREMENT = "49010e829c8455529ae8e6e57ee269d5"
COPY = "imedge_shadow"
WALK = os.path.join(REPO, "crates", "imedge-domain", "tests", "golden", "walks", "switch.snmprec")
# How long the PHP hub's record in the copy takes to grow stale (STALE_AFTER_MS), and a margin.
STALE_S = 61
# The PHP hub's own metric store of Icinga performance data: the PHP hub of php-mesh.py receives
# no performance data, so it holds no file of this or any store of its own.
PHP_STORE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e2d"


def module(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


mesh = module("php_mesh", "php-mesh.py")
hub_rows = module("hub_rows", "hub-rows.py")
rust_node = module("rust_node", "rust-node.py")


def hexed(uuid):
    return f"UNHEX('{uuid.replace('-', '')}')"


class Php:
    """The PHP hub of php-mesh.py: its database and its UUID."""

    def __init__(self):
        self.uuid = os.environ["IMEDGE_MESH_HUB"]
        self.listener = os.environ["IMEDGE_MESH_LISTENER"]
        work = os.path.dirname(os.path.dirname(os.environ["IMEDGE_MESH_HUB_SOCKET"]))
        self.db = os.path.join(work, "mysql.sock")
        self.redis = os.path.join(work, "home", "redis", "redis.sock")

    def sql(self, statement, database="imedge"):
        return hub_rows.mariadb(self.db, statement, database)

    def assign(self):
        """The edge node and its two targets in the PHP hub's database, as Icinga Web 2 writes
        them; the rows of an earlier run go first."""
        self.remove()
        self.sql(f"INSERT INTO datanode (uuid, label, db_stream_position) VALUES "
                 f"({hexed(NODE)}, 'shadow-edge', '0-0')")
        for target, address in TARGETS.items():
            self.target(target, address, hub_rows.MESH_LIFECYCLE)

    def target(self, target, address, lifecycle):
        """A target of the edge node at `address` in `lifecycle`, as Icinga Web 2 writes one."""
        host, port = address.rsplit(":", 1)
        self.sql("INSERT INTO snmp_agent (agent_uuid, credential_uuid, datanode_uuid, "
                 "lifecycle_uuid, environment_uuid, ip_address, ip_protocol, snmp_port, label) "
                 f"VALUES ({hexed(target)}, UNHEX('{hub_rows.MESH_CREDENTIAL}'), {hexed(NODE)}, "
                 f"UNHEX('{lifecycle}'), UNHEX('{hub_rows.MESH_ENVIRONMENT}'), "
                 f"INET6_ATON('{host}'), 'ipv4', {port}, 'shadow {address}')")

    def remove(self):
        """Removes every row of the script's node, targets, and drift from the PHP hub's
        database, and the PHP hub's copy of the node's stream in its Redis.

        The PHP hub reads a node's stream into its Redis, from the last entry it holds there, and
        writes its database from that copy, from the position `datanode` stores. Kept, the copy
        holds an earlier run's entries, all above the position `0-0` of the new `datanode` row:
        the PHP hub writes them anew, the rows of polls the new node has not made yet, which the
        Rust hub lacks until the node writes the same rows again
        (`docs/backlog/php-hub-writes-its-redis-copy-of-a-stream-anew-after-a-reset.md`)."""
        subprocess.run(["redis-cli", "-s", self.redis, "DEL", f"db-stream-{NODE}"],
                       check=True, capture_output=True)
        statements = ["SET FOREIGN_KEY_CHECKS = 0"]
        for target in [*TARGETS, DRIFT_TARGET]:
            for table, column in hub_rows.touched_tables().items():
                statements.append(f"DELETE FROM `{table}` WHERE `{column}` = {hexed(target)}")
        statements += [f"DELETE FROM datanode WHERE uuid = {hexed(NODE)}",
                       "SET FOREIGN_KEY_CHECKS = 1"]
        self.sql("; ".join(statements))

    def copy(self):
        """Step 2 of the runbook: the copy of the database from one consistent snapshot."""
        user = getpass.getuser()
        self.sql(f"DROP DATABASE IF EXISTS {COPY}; CREATE DATABASE {COPY} "
                 "CHARACTER SET utf8mb4 COLLATE utf8mb4_bin")
        dump = subprocess.Popen(["mariadb-dump", "--no-defaults", "-S", self.db, "-u", user,
                                 "--single-transaction", "imedge"], stdout=subprocess.PIPE)
        subprocess.run(["mariadb", "--no-defaults", "-S", self.db, "-u", user, COPY],
                       stdin=dump.stdout, check=True)
        dump.stdout.close()
        if dump.wait() != 0:
            sys.exit("mariadb-dump failed")
        copied = time.monotonic()
        self.tenant_column(COPY, True)
        return copied

    def tenant_column(self, database, present):
        """Adds or drops `snmp_credential.tenant_uuid` of migration 15, which `php-mesh.py` drops
        for the PHP hub's snmp feature
        (docs/backlog/php-hub-cannot-ship-credentials-of-schema-15.md), and which the Rust hub
        and the comparison read at version 15."""
        there = self.sql("SELECT COUNT(*) FROM information_schema.columns WHERE table_schema = "
                         f"'{database}' AND table_name = 'snmp_credential' AND "
                         "column_name = 'tenant_uuid'", database)[0][0] != "0"
        if present and not there:
            # ALGORITHM=COPY rebuilds the table: an instant change keeps each dropped column in
            # the row's size, until the table refuses another.
            self.sql("ALTER TABLE snmp_credential ADD COLUMN tenant_uuid VARBINARY(16) NULL "
                     "DEFAULT NULL AFTER credential_name, ALGORITHM=COPY", database)
        elif not present and there:
            self.sql("ALTER TABLE snmp_credential DROP COLUMN tenant_uuid, ALGORITHM=COPY",
                     database)

    def position(self, database="imedge"):
        found = self.sql(f"SELECT db_stream_position, COALESCE(db_stream_error, '') FROM "
                         f"datanode WHERE uuid = {hexed(NODE)}", database)
        return tuple(found[0]) if found else (None, None)

    def has_rows(self, database):
        return all(self.sql(f"SELECT COUNT(*) FROM snmp_system_info WHERE uuid = "
                            f"{hexed(target)}", database)[0][0] != "0" for target in TARGETS)


def node_config(workdir, php, hub_link=""):
    pki = os.path.join(workdir, "pki")
    return f"""[node]
uuid = "{NODE}"
name = "shadow-edge"
role = "edge"
socket = "{os.path.join(workdir, 'node.sock')}"
state = "{os.path.join(workdir, 'state.redb')}"
connections = ["{php.listener}"]

[mesh]
ca = "{pki}/ca.pem"
certificate = "{pki}/node.pem"
key = "{pki}/node.key"

[mesh.peers]
"{php.listener}" = "{php.uuid}"

[metric-stores."{os.path.join(workdir, 'metrics')}"]
name = "snmp"
uuid = "{STORE}"
{hub_link}"""


def hub_config(workdir, php, address):
    user = getpass.getuser()
    return (f'[node]\nuuid = "{SHADOW_HUB}"\nname = "shadow-hub"\nrole = "hub"\n'
            f'[hub]\nstate_directory = "{os.path.join(workdir, "hub-state")}"\n'
            f'admin_socket = "{os.path.join(workdir, "hub-admin.sock")}"\n'
            f'[hub-link]\nlisten = "{address}"\n'
            f'[store]\nbackend = "mysql"\n[store.mysql]\nsocket = "{php.db}"\n'
            f'database = "{COPY}"\nuser = "{user}"\n')


def free_address():
    with socketlib.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return f"127.0.0.1:{probe.getsockname()[1]}"


def bound_paths(pid):
    """The paths of the Unix sockets the process `pid` holds."""
    inodes = baseline.socket_inodes(pid)
    paths = []
    with open("/proc/net/unix", encoding="ascii") as handle:
        for line in handle.readlines()[1:]:
            fields = line.split()
            if len(fields) >= 8 and int(fields[6]) in inodes:
                paths.append(fields[7])
    return paths


class Run:
    def __init__(self, args, bench, php):
        self.args, self.bench, self.php = args, bench, php
        self.work = args.workdir
        self.hub_path = os.path.join(self.work, "hub.toml")
        self.node_path = os.path.join(self.work, "node.toml")
        self.php_path = os.path.join(self.work, "php.toml")
        self.reports = os.path.join(self.work, "reports")
        self.hub = self.node = None
        self.report, self.ok, self.settling = {}, True, []

    def check(self, name, holds, detail=""):
        print(f"{'ok  ' if holds else 'FAIL'} {name}{': ' + str(detail) if detail else ''}",
              flush=True)
        self.report[name] = {"holds": bool(holds), "detail": detail}
        self.ok = self.ok and bool(holds)

    def start_hub(self, copied):
        wait = STALE_S - (time.monotonic() - copied)
        if wait > 0:
            baseline.log(f"step 5: waiting {wait:.0f} s until the PHP hub's record in the copy "
                         "is stale")
            time.sleep(wait)
        log = os.path.join(self.work, "hub.log")
        start = os.path.getsize(log) if os.path.exists(log) else 0
        self.hub = self.bench.processes.start(
            [self.args.hub_binary, "run", "--config", self.hub_path], log)
        host, port = self.address.rsplit(":", 1)

        def listening():
            baseline.alive(self.hub, "the Rust hub")
            try:
                socketlib.create_connection((host, int(port)), timeout=1).close()
                return True
            except OSError:
                return False
        baseline.wait_for(listening, 60, "the hub link of the Rust hub")
        with open(log, encoding="utf-8", errors="replace") as handle:
            handle.seek(start)
            started = handle.read()
        self.check("the Rust hub removed the PHP hub's stale record of the copy",
                   "removed 1 stopped or stale records of hubs" in started)

    def stop_hub(self):
        self.bench.processes.stop(self.hub)
        self.hub = None

    def start_node(self):
        self.node = self.bench.processes.start([self.args.binary, "run", "--config",
                                                self.node_path],
                                               os.path.join(self.work, "node.log"))

    def stop_node(self):
        self.bench.processes.stop(self.node)
        self.node = None

    def hub_cli(self, *args, stdin=None):
        return subprocess.run([self.args.hub_binary, *args, "--config", self.hub_path],
                              capture_output=True, text=True, check=False, input=stdin)

    def set_up(self):
        baseline.log("step 1: the edge node joins the PHP hub, which assigns it two targets")
        self.php.assign()
        with open(self.node_path, "w", encoding="utf-8") as handle:
            handle.write(node_config(self.work, self.php))
        rust_node.join_the_hub(self.args.binary, self.node_path)
        baseline.log("step 2: the copy of the PHP hub's database")
        copied = self.php.copy()
        baseline.log("steps 3 and 4: hub.toml and php.toml")
        self.address = free_address()
        with open(self.hub_path, "w", encoding="utf-8") as handle:
            handle.write(hub_config(self.work, self.php, self.address))
        with open(self.php_path, "w", encoding="utf-8") as handle:
            handle.write(f'[store.mysql]\nsocket = "{self.php.db}"\ndatabase = "imedge"\n'
                         f'user = "{getpass.getuser()}"\n')
        baseline.log("step 6: the Rust hub starts")
        self.start_hub(copied)
        baseline.log("step 7: the edge node enrolls at the Rust hub and starts")
        issued = self.hub_cli("enrollment", "issue", "--tenant", "default", "--roles",
                              "peer,control", "--node", NODE)
        if issued.returncode != 0:
            sys.exit(f"enrollment issue: {issued.stderr}")
        token = issued.stdout.strip().splitlines()[-1]
        enrolled = subprocess.run([self.args.binary, "enroll", "--address", self.address,
                                   "--pki", os.path.join(self.work, "hub-pki"), "--config",
                                   self.node_path], input=token + "\n", capture_output=True,
                                  text=True, check=False)
        self.check("the edge node enrolled at the Rust hub", enrolled.returncode == 0,
                   enrolled.stderr.strip()[-300:])
        with open(self.node_path, encoding="utf-8") as handle:
            self.check("the enrollment wrote [hub-link]", "[hub-link]" in handle.read())
        self.start_node()

    def compare(self, what):
        """Runs the comparison until both hubs stand at the same position of the node's stream,
        for at most `--settle` seconds; returns the last report and whether the command
        succeeded. A run reads both hubs again while one has written an entry the other has not
        yet, for up to its `--catch-up`; at the same position both hold the same rows, since each
        writes the rows of its entries and its position in one transaction."""
        report, ok = {}, False
        deadline = time.monotonic() + self.args.settle
        while True:
            baseline.alive(self.hub, "the Rust hub")
            baseline.alive(self.node, "the edge node")
            before = set(glob.glob(os.path.join(self.reports, "*.json")))
            # The PHP hub reads the column only to ship credentials, which it does not while the
            # comparison runs.
            self.php.tenant_column("imedge", True)
            try:
                ran = self.hub_cli("compare", self.php_path, "--reports", self.reports,
                                   "--node", NODE, "--php-store", PHP_STORE)
            finally:
                self.php.tenant_column("imedge", False)
            written = sorted(set(glob.glob(os.path.join(self.reports, "*.json"))) - before)
            if not written:
                sys.exit(f"the comparison wrote no report: {ran.stdout}{ran.stderr}")
            with open(written[-1], encoding="utf-8") as handle:
                report = json.load(handle)
            ok = ran.returncode == 0
            node = [n for n in report["nodes"] if n["uuid"] == NODE]
            if node and node[0]["php_position"] == node[0]["rust_position"]:
                break
            if time.monotonic() > deadline:
                break
            settled = {"what": what, "report": os.path.basename(written[-1]),
                       "positions": [(n["php_position"], n["rust_position"]) for n in node],
                       "differences": len(report["differences"])}
            self.settling.append(settled)
            baseline.log(f"{what}: the hubs stand at different positions, again in 20 s: "
                         f"{ran.stdout.strip()[-300:]}")
            time.sleep(20)
        return report, ok

    def check_running(self):
        baseline.log(f"both hubs read the edge node's stream; waiting up to {self.args.poll} s "
                     "for the rows of both targets")
        baseline.wait_for(lambda: baseline.alive(self.node, "the edge node")
                          and self.php.has_rows("imedge") and self.php.has_rows(COPY),
                          self.args.poll, "rows of both targets at both hubs")
        settings = subprocess.run(
            [self.args.binary, "rpc", "--socket", os.path.join(self.work, "node.sock"),
             "--command", "node.getHubSettings"], capture_output=True, text=True, check=False)
        followed = (json.loads(settings.stdout).get("followedHub")
                    if settings.returncode == 0 else None)
        self.check("the edge node follows the PHP hub", followed in ("php-hub", self.php.uuid),
                   settings.stdout.strip()[-400:])
        php_at, rust_at = self.php.position(), self.php.position(COPY)
        self.check("each hub reads the stream without error",
                   php_at[1] == "" and rust_at[1] == "" and php_at[0] not in (None, "0-0")
                   and rust_at[0] not in (None, "0-0"), {"php": php_at, "rust": rust_at})
        stream = self.hub_cli("stream", NODE)
        self.check("imedge-hub stream shows the node's position", stream.returncode == 0,
                   stream.stdout.strip())
        admin = os.path.join(self.work, "hub-admin.sock")
        bound = bound_paths(self.hub.pid)
        self.check("the Rust hub binds no socket but its admin socket", bound == [admin], bound)
        with open(self.hub_path, encoding="utf-8") as handle:
            config = handle.read()
        hub_section = config.split("[hub]", 1)[1].split("[", 1)[0]
        self.check("the Rust hub names no local socket and no Icinga API",
                   not any(line.startswith("socket") for line in hub_section.splitlines())
                   and "[icinga" not in config)

    def check_comparison(self):
        report, ok = self.compare("the comparison")
        self.check("the comparison reports no difference of G-4", ok and not report["differences"],
                   report["differences"][:5])
        self.check("the comparison compared rows", report["compared"].get("rows", 0) > 0,
                   report["compared"])
        self.php.target(DRIFT_TARGET, DRIFT_ADDRESS, RETIREMENT)
        report, ok = self.compare("the drift")
        drift = [(d["target"], d["table"], d["column"]) for d in report["drift"]]
        self.check("a target written after the copy is drift, not a difference",
                   ok and not report["differences"]
                   and drift == [(DRIFT_TARGET, "target", "(absent)")], report["drift"][:5])
        markdown = sorted(glob.glob(os.path.join(self.reports, "*.md")))
        self.check("each run keeps its report", len(markdown) >= 2
                   and len(markdown) == len(glob.glob(os.path.join(self.reports, "*.json"))),
                   len(markdown))

    def take_again(self):
        baseline.log("take the copy again: the hub stops, the copy is taken again")
        self.stop_hub()
        copied = self.php.copy()
        self.start_hub(copied)
        report, ok = self.compare("after the new copy")
        self.check("after the new copy, neither drift nor a difference",
                   ok and not report["differences"] and not report["drift"],
                   {"differences": report["differences"][:5], "drift": report["drift"][:5]})

    def stop(self):
        baseline.log("stop: the hub stops, the edge node loses its [hub-link] and restarts")
        self.stop_hub()
        self.stop_node()
        with open(self.node_path, "w", encoding="utf-8") as handle:
            handle.write(node_config(self.work, self.php))
        before = self.php.position()
        self.start_node()
        time.sleep(30)
        baseline.alive(self.node, "the edge node")
        after = self.php.position()
        self.check("without the Rust hub the PHP hub reads the stream on", after[1] == ""
                   and after[0] is not None, {"before": before, "after": after})
        self.php.sql(f"DROP DATABASE {COPY}")
        self.check("the copy is dropped", not self.php.sql(f"SHOW DATABASES LIKE '{COPY}'"))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--workdir", default="/var/tmp/imedge-shadow-hub")
    parser.add_argument("--binary", help="the edge node's program imedge")
    parser.add_argument("--hub-binary", help="an imedge-hub built with the Cargo feature mysql")
    parser.add_argument("--poll", type=int, default=300,
                        help="seconds to wait for the rows of both targets at both hubs")
    parser.add_argument("--settle", type=int, default=300,
                        help="seconds the comparison may take to find both hubs at the same "
                             "position of the node's stream")
    parser.add_argument("--keep", action="store_true",
                        help="keep the copy and the rows in the PHP hub's database at the end, "
                             "for a look by hand; the next run removes them")
    args = parser.parse_args()
    php = Php()
    if args.binary is None:
        subprocess.run(["cargo", "build", "-q", "-p", "imedge-node"], cwd=REPO, check=True)
        args.binary = os.path.join(REPO, "target", "debug", "imedge")
    if args.hub_binary is None:
        subprocess.run(["cargo", "build", "-q", "-p", "imedge-hub", "--features", "mysql"],
                       cwd=REPO, check=True)
        args.hub_binary = os.path.join(REPO, "target", "debug", "imedge-hub")
    if os.path.exists(args.workdir):
        if not os.path.exists(os.path.join(args.workdir, baseline.MARKER)):
            sys.exit(f"{args.workdir} exists and is not a working directory of the harness")
        shutil.rmtree(args.workdir)
    os.makedirs(args.workdir)
    open(os.path.join(args.workdir, baseline.MARKER), "w", encoding="ascii").close()
    bench = baseline.Bench(argparse.Namespace(walk=WALK, simulators=1), args.workdir)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    run = Run(args, bench, php)
    try:
        bench.start_simulators(list(TARGETS.values()))
        run.set_up()
        run.check_running()
        run.check_comparison()
        run.take_again()
        run.stop()
    finally:
        bench.processes.stop_all()
        baseline.reap(args.workdir, grace=10)
        # The PHP hub writes what it read of the node's stream before the node stopped.
        time.sleep(5)
        php.tenant_column("imedge", False)
        if not args.keep:
            php.remove()
            php.sql(f"DROP DATABASE IF EXISTS {COPY}")
        run.report["settling"] = run.settling
        with open(os.path.join(args.workdir, "report.json"), "w", encoding="utf-8") as handle:
            json.dump(run.report, handle, indent=1, ensure_ascii=False)
        print(f"report: {os.path.join(args.workdir, 'report.json')}", flush=True)
    sys.exit(0 if run.ok else 1)


if __name__ == "__main__":
    main()
