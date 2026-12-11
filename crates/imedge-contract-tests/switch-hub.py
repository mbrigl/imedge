"""Follows the README's runbook of the switch of the hub, and its rollback, in the Dev Container.

    python3 crates/imedge-contract-tests/switch-hub.py [--workdir DIR] [--binary PATH]
        [--hub-binary PATH] [--poll SECONDS] [--mode mysql|sqlite|both] [--no-web]

For the Dev Container alone: the script stops and starts the PHP hub of `php-mesh.py`, writes and
removes rows of its own in the PHP hub's database, and changes its schema around each run of the
Rust hub as `shadow-hub.py` does. Never point it at a PHP hub in production.

Ticket 22 of the hub. The PHP hub of `php-mesh.py`, with its MariaDB, is the production hub; the
script takes the one its `IMEDGE_MESH_*` variables name, and else starts `php-mesh.py` itself and
stops it at the end. It follows the runbook "Switching the hub" as an operator would on a hub
host, with the paths of its working directory in place of `/etc/imedge-hub` and
`/var/lib/imedge-hub`, and with commands of its own in place of systemd, which the Dev Container
does not run; `imedge-hub switch` and `packaging/imedge-hub-rollback.sh` take them by their options:

- the PHP hub's stop ends its daemon, the topmost PHP process above the worker its table of
  instances names, and every process below it, the workers in sessions of their own included,
  checks that its listener accepts no connection, and keeps its command line, environment, and
  directory, from which its start starts it again and checks that the new daemon binds the
  listener (`php-stop`, `php-start` of this script);
- the hubs run as processes of this script's own (`hub-start`, `hub-stop`); the hub after the
  switch binds `[hub] socket` in the working directory, in place of the socket unit;
- the socket unit's enable links `/run/imedge/node.sock`, which Icinga Web 2 of
  `bench/icingaweb2.sh` opens, to that socket, and the rollback's tmpfiles step links it back to
  the PHP hub's socket; the links found at the start are put back at the end.

Set up, as in shadow operation: two Rust edge nodes join the PHP hub over `[mesh.peers]` and follow
it, each with two targets of a recorded walk; the shadow hub runs, in MySQL mode on a copy of the
PHP hub's database, in SQLite mode on an import of it; both edge nodes enroll at it.

MySQL mode: Icinga Web 2 shows both edge nodes on the PHP hub; the switch stops the PHP hub and the
shadow hub and starts the hub on the PHP hub's database; neither edge node changes its followed
hub until `imedge hub follow` runs on it; then each follows the hub, which reads each node's
stream on from the position the PHP hub stored, without an error; Icinga Web 2 shows both nodes
and stores a target through its form; the rows and RRD files of before are all there, and the rows
of the targets' tables that change only with the device and the rows of their RRD files are all
still there unchanged, as are the values of two RRD files of each node that hold values in a
span before the switch, read through the node's rrdcached.
The positions the hub stores, sampled every second, start at the PHP hub's and go on without a
step back; a duplicate the hub would write is not observable in the rows, nor is each entry, and
the hub's ingest guards against one by dropping every entry at or below the stored position.
Icinga Web 2 is asked for its node list every second during the switch; between the PHP hub's
stop and the hub's start each page arrives without an error of PHP. The rollback
stops the hub and starts the PHP hub on the same database, which keeps the hub's rows;
`imedge hub follow` with the PHP hub's UUID makes each node follow it again, from the position the
hub stored, and Icinga Web 2 works on.

SQLite mode: the shadow hub runs on an import, with a token of its own; the switch imports again
after the PHP hub's stop and keeps the token file; each node followed to the hub streams on from
the position the import took; the rollback starts the PHP hub on its database, and each node
follows it again.

At the end the script stops every process it started, puts the links back, and removes from the
PHP hub's database the rows it wrote there. It writes `report.json` into the working directory and
exits 0 when every step holds.

Verifies: DAT-mysql-mode-ends-with-rest, API-hub-link-drops-deleted-nodes
Verifies: API-mysql-hub-serves-local-socket
"""

import argparse
import getpass
import glob
import importlib.util
import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(REPO, "bench"))

import baseline  # noqa: E402

EDGES = {
    "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f51": {
        "name": "switch-edge-a", "store": "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e51",
        "targets": {"5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e52": "127.0.0.1:26231",
                    "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e53": "127.0.0.1:26232"}},
    "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f52": {
        "name": "switch-edge-b", "store": "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e54",
        "targets": {"5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e55": "127.0.0.1:26233",
                    "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e56": "127.0.0.1:26234"}},
}
HUBS = {"mysql": "0b5e7a1d-6c2f-4a8e-9d3b-1f4e5a6b7c51",
        "sqlite": "0b5e7a1d-6c2f-4a8e-9d3b-1f4e5a6b7c52"}
FORM_TARGET = "127.0.0.1:26239"
COPY = "imedge_shadow"
WALK = os.path.join(REPO, "crates", "imedge-domain", "tests", "golden", "walks", "switch.snmprec")
STALE_S = 61
WEB_PORT = 26691
WEB_NAME = "switchhub22"
NODE_SOCKET = "/run/imedge/node.sock"
# The tables of a target whose rows change by nature between two polls: health and interface state.
CHANGING = ("snmp_target_health", "snmp_interface_status")


def module(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, file))
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


def hexed(uuid):
    return f"UNHEX('{uuid.replace('-', '')}')"


def state_of(path):
    if not os.path.exists(path):
        return {}
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def keep_state(path, **changed):
    state = {**state_of(path), **changed}
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(state, handle)


def stat_fields(pid):
    """The fields of `/proc/<pid>/stat` after the command, from the state on; None once gone."""
    try:
        with open(f"/proc/{pid}/stat", encoding="ascii", errors="replace") as handle:
            return handle.read().rsplit(")", 1)[1].split()
    except (FileNotFoundError, ProcessLookupError):
        return None


def gone(pid, within):
    deadline = time.monotonic() + within
    while time.monotonic() < deadline:
        fields = stat_fields(pid)
        if fields is None or fields[0] == "Z":
            return True
        time.sleep(0.2)
    return False


def end_group(pid):
    try:
        group = os.getpgid(pid)
        os.killpg(group, signal.SIGTERM)
    except ProcessLookupError:
        return
    gone(pid, 30)
    # The PHP node's workers run in shells that ignore SIGTERM, and outlive their daemon.
    try:
        os.killpg(group, signal.SIGKILL)
    except ProcessLookupError:
        pass
    gone(pid, 10)


def program(pid):
    try:
        return os.path.basename(os.readlink(f"/proc/{pid}/exe"))
    except OSError:
        return ""


def php_daemon(pid):
    """The PHP daemon of the process `pid`: the topmost of its ancestors, itself included, that
    runs PHP. The PHP node's workers, such as the inventory streamer that its table of instances
    names, run below the daemon in shells and sessions of their own, and the daemon renames its
    command line."""
    daemon = pid
    while pid > 1:
        if program(pid).startswith("php"):
            daemon = pid
        fields = stat_fields(pid)
        pid = int(fields[1]) if fields else 0
    return daemon


def tree(pid):
    """The process `pid` and every process below it."""
    children = {}
    for entry in os.listdir("/proc"):
        if entry.isdigit():
            fields = stat_fields(int(entry))
            if fields:
                children.setdefault(int(fields[1]), []).append(int(entry))
    found, todo = [], [pid]
    while todo:
        current = todo.pop()
        found.append(current)
        todo.extend(children.get(current, []))
    return found


def end_tree(pid):
    """Ends the process `pid` and every process below it, the workers in sessions of their own
    included, by SIGTERM and then SIGKILL; true once every one is gone."""
    members = tree(pid)
    for member in members:
        try:
            os.kill(member, signal.SIGTERM)
        except ProcessLookupError:
            pass
    gone(pid, 30)
    for member in set(members) | set(tree(pid)):
        try:
            os.kill(member, signal.SIGKILL)
        except ProcessLookupError:
            pass
    return all(gone(member, 10) for member in members)


def listening(address):
    """The processes that hold a socket listening on the TCP port of `address`."""
    port = int(address.rsplit(":", 1)[1])
    inodes = set()
    for table in ("/proc/net/tcp", "/proc/net/tcp6"):
        with open(table, encoding="ascii") as handle:
            for line in handle.readlines()[1:]:
                parts = line.split()
                if parts[3] == "0A" and int(parts[1].rsplit(":", 1)[1], 16) == port:
                    inodes.add(f"socket:[{parts[9]}]")
    holders = set()
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            fds = os.listdir(f"/proc/{entry}/fd")
        except OSError:
            continue
        for fd in fds:
            try:
                if os.readlink(f"/proc/{entry}/fd/{fd}") in inodes:
                    holders.add(int(entry))
            except OSError:
                pass
    return holders


# The commands the switch and the rollback run in place of systemd.

def php_stop(state_path, db_socket, php):
    """Stops the PHP hub of the fresh record in its table of instances, as `systemctl disable
    --now imedge` does: its daemon and every process below it; checks that its listener accepts
    no connection, and keeps what starts it again."""
    found = baseline_sql(db_socket, "SELECT pid FROM daemon_info WHERE ts_stopped IS NULL AND "
                         "php_version <> '' ORDER BY ts_last_update DESC LIMIT 1")
    if not found:
        sys.exit("no fresh record of the PHP hub")
    # The record names a worker; the daemon is the topmost PHP process above it, whose command
    # is the PHP program that php-mesh.py names with `daemon`.
    pid = php_daemon(int(found[0][0]))
    command = [php, "daemon"]
    # The daemon's title overwrites its environment, so the start takes php-mesh.py's
    # (`baseline.Bench.node_env`): the home and the control socket of the hub.
    control = os.environ["IMEDGE_MESH_HUB_SOCKET"]
    env = {**os.environ, "HOME": os.path.dirname(control), "IMEDGE_SOCKET": control, "_": php}
    keep_state(state_path, php={"command": command, "env": env, "cwd": os.readlink(
        f"/proc/{pid}/cwd")})
    if not end_tree(pid):
        sys.exit(f"the PHP hub's daemon {pid} or a process below it still runs")
    listener = os.environ["IMEDGE_MESH_LISTENER"]
    host, port = listener.rsplit(":", 1)
    if port_open(host, int(port)):
        sys.exit(f"{listener} still accepts connections after the PHP hub's stop")
    keep_state(state_path, php_stopped=time.time())


def php_start(state_path):
    php = state_of(state_path)["php"]
    with open(os.path.join(php["cwd"], "node.log"), "ab") as log:
        process = subprocess.Popen(php["command"], env=php["env"], cwd=php["cwd"], stdout=log,
                                   stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                   start_new_session=True)
    keep_state(state_path, php_pid=process.pid)
    # The PHP hub of php-mesh.py listens by a call that it does not keep across a restart.
    listener = os.environ["IMEDGE_MESH_LISTENER"]
    deadline = time.monotonic() + 120
    while True:
        client = None
        try:
            client = baseline.phpnode.ControlSocket(os.environ["IMEDGE_MESH_HUB_SOCKET"])
            client.request("node.listen", [listener, False])
            if listening(listener) & set(tree(process.pid)):
                return
            raise OSError(f"no process of the new daemon listens on {listener}")
        except (OSError, baseline.phpnode.RpcError):
            if time.monotonic() > deadline or process.poll() is not None:
                holders = sorted(listening(listener))
                sys.exit(f"the PHP hub's new daemon {process.pid} does not listen on {listener};"
                         f" held by {holders}")
            time.sleep(1)
        finally:
            if client is not None:
                client.close()


def hub_start(state_path, binary, config, log_path, socket=None):
    keep_state(state_path, hub_started=time.time())
    if socket is not None:
        with open(config, encoding="utf-8") as handle:
            text = handle.read()
        if "\nsocket = " not in text.split("[hub]", 1)[1].split("\n[", 1)[0]:
            text = text.replace("[hub]\n", f'[hub]\nsocket = "{socket}"\n', 1)
            with open(config, "w", encoding="utf-8") as handle:
                handle.write(text)
    with open(log_path, "ab") as log:
        process = subprocess.Popen([binary, "run", "--config", config], stdout=log,
                                   stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                   start_new_session=True)
    keep_state(state_path, hub=process.pid)


def hub_stop(state_path):
    pid = state_of(state_path).get("hub")
    if pid:
        end_group(pid)
        keep_state(state_path, hub=None)


def baseline_sql(socket, statement, database="imedge"):
    result = subprocess.run(["mariadb", "--no-defaults", "-S", socket, "-u", getpass.getuser(),
                             "-N", "-B", database, "-e", statement], capture_output=True,
                            text=True, check=True)
    return [line.split("\t") for line in result.stdout.splitlines()]


def link_socket(target):
    subprocess.run(["sudo", "-n", "mkdir", "-p", os.path.dirname(NODE_SOCKET)], check=True)
    subprocess.run(["sudo", "-n", "ln", "-sfn", target, NODE_SOCKET], check=True)


class Mesh:
    """The PHP hub of php-mesh.py: its database, its home, and its processes."""

    def __init__(self, work):
        self.started = None
        if "IMEDGE_MESH_HUB" not in os.environ:
            self.start(work)
        self.uuid = os.environ["IMEDGE_MESH_HUB"]
        self.listener = os.environ["IMEDGE_MESH_LISTENER"]
        self.control = os.environ["IMEDGE_MESH_HUB_SOCKET"]
        self.home = os.path.dirname(self.control)
        self.work = os.path.dirname(self.home)
        self.db = os.path.join(self.work, "mysql.sock")
        self.redis = os.path.join(self.home, "redis", "redis.sock")

    def start(self, work):
        baseline.log("php-mesh.py: the PHP hub starts")
        # Beside the working directory, not in it, whose processes the end reaps first.
        mesh_work = work.rstrip("/") + "-mesh"
        log = open(os.path.join(work, "php-mesh.log"), "w", encoding="utf-8")
        self.started = subprocess.Popen(
            [sys.executable, os.path.join(HERE, "php-mesh.py"), "--workdir", mesh_work],
            stdout=subprocess.PIPE, stderr=log, text=True, start_new_session=True)
        deadline = time.monotonic() + 900
        for line in self.started.stdout:
            if line.startswith("IMEDGE_MESH_PEER="):
                for pair in line.split():
                    key, value = pair.split("=", 1)
                    os.environ[key] = value
                return
            if time.monotonic() > deadline:
                break
        sys.exit("php-mesh.py printed no environment; see php-mesh.log")

    def stop(self, state_path):
        if self.started is None:
            return
        pid = state_of(state_path).get("php_pid")
        if pid:
            end_tree(pid)
        self.started.send_signal(signal.SIGTERM)
        try:
            self.started.wait(120)
        except subprocess.TimeoutExpired:
            self.started.kill()
        baseline.reap(os.path.dirname(self.work), grace=10)

    def sql(self, statement, database="imedge"):
        return baseline_sql(self.db, statement, database)

    def assign(self):
        self.remove()
        for node, edge in EDGES.items():
            self.sql(f"INSERT INTO datanode (uuid, label, db_stream_position) VALUES "
                     f"({hexed(node)}, '{edge['name']}', '0-0')")
            for target, address in edge["targets"].items():
                host, port = address.rsplit(":", 1)
                self.sql("INSERT INTO snmp_agent (agent_uuid, credential_uuid, datanode_uuid, "
                         "lifecycle_uuid, environment_uuid, ip_address, ip_protocol, snmp_port, "
                         f"label) VALUES ({hexed(target)}, UNHEX('{hub_rows.MESH_CREDENTIAL}'), "
                         f"{hexed(node)}, UNHEX('{hub_rows.MESH_LIFECYCLE}'), "
                         f"UNHEX('{hub_rows.MESH_ENVIRONMENT}'), INET6_ATON('{host}'), 'ipv4', "
                         f"{port}, 'switch {address}')")

    def targets(self):
        found = [t for edge in EDGES.values() for t in edge["targets"]]
        form = self.sql("SELECT LOWER(HEX(agent_uuid)) FROM snmp_agent WHERE ip_address = "
                        f"INET6_ATON('{FORM_TARGET.split(':')[0]}') AND snmp_port = "
                        f"{FORM_TARGET.split(':')[1]}")
        return found + [row[0] for row in form]

    def remove(self):
        for node in EDGES:
            subprocess.run(["redis-cli", "-s", self.redis, "DEL", f"db-stream-{node}"],
                           check=False, capture_output=True)
        statements = ["SET FOREIGN_KEY_CHECKS = 0"]
        for target in self.targets():
            for table, column in hub_rows.touched_tables().items():
                statements.append(f"DELETE FROM `{table}` WHERE `{column}` = "
                                  f"UNHEX('{target.replace('-', '')}')")
        for node in [*EDGES, *HUBS.values()]:
            statements.append(f"DELETE FROM datanode WHERE uuid = {hexed(node)}")
        statements.append("SET FOREIGN_KEY_CHECKS = 1")
        self.sql("; ".join(statements))

    def counts(self):
        """The rows of each table of the edge nodes' targets."""
        found = {}
        for table, column in hub_rows.touched_tables().items():
            condition = " OR ".join(f"`{column}` = {hexed(t)}" for edge in EDGES.values()
                                    for t in edge["targets"])
            found[table] = int(self.sql(f"SELECT COUNT(*) FROM `{table}` WHERE {condition}")[0][0])
        return found

    def position(self, node):
        found = self.sql(f"SELECT db_stream_position, COALESCE(db_stream_error, '') FROM "
                         f"datanode WHERE uuid = {hexed(node)}")
        return tuple(found[0]) if found else (None, None)

    def records(self):
        """The PHP records of the table of instances, with the server's time, and the processes
        that run PHP, for a check that fails."""
        rows = self.sql("SELECT pid, ts_last_update, COALESCE(ts_stopped, ''), "
                        "UNIX_TIMESTAMP() * 1000 FROM daemon_info WHERE php_version <> ''")
        php = [f"{pid} {program(int(pid))} up {stat_fields(int(pid))[1]}"
               for pid in os.listdir("/proc") if pid.isdigit()
               and program(int(pid)).startswith("php") and stat_fields(int(pid))]
        return {"records": rows, "processes": php}

    def fresh_php(self):
        return bool(self.sql("SELECT 1 FROM daemon_info WHERE ts_stopped IS NULL AND "
                             "php_version <> '' AND ts_last_update >= "
                             "UNIX_TIMESTAMP() * 1000 - 60000"))


def position_key(position):
    if not position:
        return (-1, -1)
    ms, seq = position.split("-")
    return (int(ms), int(seq))


class Run:
    def __init__(self, args, bench, mesh):
        self.args, self.bench, self.mesh = args, bench, mesh
        self.work = args.workdir
        self.state = os.path.join(self.work, "processes.json")
        self.php_path = os.path.join(self.work, "php.toml")
        self.nodes = {}
        self.report, self.ok = {}, True
        self.web = None
        self.script = [sys.executable, os.path.abspath(__file__)]

    def check(self, name, holds, detail=""):
        mark = "ok  " if holds else "FAIL"
        print(f"{mark} {name}{': ' + str(detail) if detail else ''}", flush=True)
        self.report[name] = {"holds": bool(holds), "detail": detail}
        self.ok = self.ok and bool(holds)

    def command(self, *words):
        return " ".join(f"'{w}'" for w in [*self.script, *words])

    # The edge nodes.

    def node_dir(self, node):
        return os.path.join(self.work, EDGES[node]["name"])

    def node_path(self, node):
        return os.path.join(self.node_dir(node), "node.toml")

    def write_node(self, node):
        work, edge = self.node_dir(node), EDGES[node]
        os.makedirs(work, exist_ok=True)
        pki = os.path.join(work, "pki")
        with open(self.node_path(node), "w", encoding="utf-8") as handle:
            handle.write(f"""[node]
uuid = "{node}"
name = "{edge['name']}"
role = "edge"
socket = "{os.path.join(work, 'node.sock')}"
state = "{os.path.join(work, 'state.redb')}"
connections = ["{self.mesh.listener}"]

[mesh]
ca = "{pki}/ca.pem"
certificate = "{pki}/node.pem"
key = "{pki}/node.key"

[mesh.peers]
"{self.mesh.listener}" = "{self.mesh.uuid}"

[metric-stores."{os.path.join(work, 'metrics')}"]
name = "snmp"
uuid = "{edge['store']}"
""")

    def start_node(self, node):
        self.nodes[node] = self.bench.processes.start(
            [self.args.binary, "run", "--config", self.node_path(node)],
            os.path.join(self.node_dir(node), "node.log"))

    def stop_node(self, node):
        self.bench.processes.stop(self.nodes.pop(node))

    def followed(self, node):
        settings = subprocess.run(
            [self.args.binary, "rpc", "--socket", os.path.join(self.node_dir(node), "node.sock"),
             "--command", "node.getHubSettings"], capture_output=True, text=True, check=False)
        if settings.returncode != 0:
            return None
        return json.loads(settings.stdout).get("followedHub")

    def follow(self, node, hub):
        done = subprocess.run([self.args.binary, "hub", "follow", hub, "--config",
                               self.node_path(node)], capture_output=True, text=True, check=False)
        return done.returncode == 0, done.stderr.strip()[-300:]

    def has_rows(self):
        return all(self.mesh.sql(f"SELECT COUNT(*) FROM snmp_system_info WHERE uuid = "
                                 f"{hexed(t)}")[0][0] != "0"
                   for edge in EDGES.values() for t in edge["targets"])

    def rrd_files(self):
        return {node: len(glob.glob(os.path.join(self.node_dir(node), "metrics", "**", "*.rrd"),
                                    recursive=True)) for node in EDGES}

    def kept_values(self, window, sample=None):
        """What the switch must keep of before, value for value: the rows of each target in the
        PHP hub's database of the tables that change only with the device, with the rows of its
        RRD files, each of which must still be there unchanged, beside rows that came later,
        and the values of the first two RRD files of each edge node that hold values in
        `window`, a span that ended before the switch, or of the files of `sample`."""
        rows = {}
        for edge in EDGES.values():
            for target in edge["targets"]:
                found = {table: hub_rows.rows(self.mesh.db, table, column, target)
                         for table, column in hub_rows.TABLES.items() if table not in CHANGING}
                found.update(hub_rows.rrd_rows(self.mesh.db, target))
                rows[target] = found
        return {"rows": rows, "files": self.sampled_files(window, sample)}

    def sampled_files(self, window, sample=None):
        files = {}
        for node in EDGES:
            found = 0
            for path in sorted(glob.glob(os.path.join(self.node_dir(node), "metrics", "**",
                                                      "*.rrd"), recursive=True)):
                if sample is not None and path in sample:
                    files[path] = fetched(path, window)
                elif sample is None and found < 2:
                    values = fetched(path, window)
                    if values:
                        files[path], found = values, found + 1
        return files

    def window_with_values(self):
        """A span of the RRD files that ended before the switch, once two files of each edge
        node hold values in it."""
        deadline = time.monotonic() + self.args.poll
        while True:
            at = int(time.time()) // 60 * 60
            window = (at - 900, at - 60)
            if len(self.sampled_files(window)) == 2 * len(EDGES) \
                    or time.monotonic() > deadline:
                return window
            time.sleep(15)

    # The hubs.

    def hub_path(self, mode):
        return os.path.join(self.work, f"hub-{mode}.toml")

    def hub_cli(self, mode, *args, stdin=None):
        return subprocess.run([self.args.hub_binary, *args, "--config", self.hub_path(mode)],
                              capture_output=True, text=True, check=False, input=stdin)

    def write_hub(self, mode):
        self.address = baseline_free_address()
        user = getpass.getuser()
        text = (f'[node]\nuuid = "{HUBS[mode]}"\nname = "switch-hub-{mode}"\nrole = "hub"\n'
                f'[hub]\nstate_directory = "{os.path.join(self.work, mode + "-state")}"\n'
                f'admin_socket = "{os.path.join(self.work, mode + "-admin.sock")}"\n'
                f'[hub-link]\nlisten = "{self.address}"\n')
        if mode == "mysql":
            text += (f'[store]\nbackend = "mysql"\n[store.mysql]\nsocket = "{self.mesh.db}"\n'
                     f'database = "{COPY}"\nuser = "{user}"\n')
        with open(self.hub_path(mode), "w", encoding="utf-8") as handle:
            handle.write(text)
        with open(self.php_path, "w", encoding="utf-8") as handle:
            handle.write(f'[store.mysql]\nsocket = "{self.mesh.db}"\ndatabase = "imedge"\n'
                         f'user = "{user}"\n')

    def start_hub(self, mode):
        hub_start(self.state, self.args.hub_binary, self.hub_path(mode),
                  os.path.join(self.work, f"hub-{mode}.log"))
        host, port = self.address.rsplit(":", 1)
        baseline.wait_for(lambda: port_open(host, int(port)), 60, f"the {mode} hub's hub link")

    def enroll(self, mode, node):
        issued = self.hub_cli(mode, "enrollment", "issue", "--tenant", "default", "--roles",
                              "peer,control", "--node", node)
        if issued.returncode != 0:
            sys.exit(f"enrollment issue: {issued.stderr}")
        token = issued.stdout.strip().splitlines()[-1]
        enrolled = subprocess.run([self.args.binary, "enroll", "--address", self.address,
                                   "--pki", os.path.join(self.node_dir(node), f"hub-pki-{mode}"),
                                   "--config", self.node_path(node)], input=token + "\n",
                                  capture_output=True, text=True, check=False)
        self.check(f"{mode}: {EDGES[node]['name']} enrolled at the shadow hub",
                   enrolled.returncode == 0, enrolled.stderr.strip()[-300:])

    def shadow(self, mode):
        """The shadow operation of `mode`: the copy or the import, the hub, the enrollments."""
        baseline.log(f"{mode}: shadow operation")
        for node in list(self.nodes):
            self.stop_node(node)
        for node in EDGES:
            self.write_node(node)
        self.write_hub(mode)
        if mode == "mysql":
            copied = self.copy()
            wait = STALE_S - (time.monotonic() - copied)
            if wait > 0:
                baseline.log(f"waiting {wait:.0f} s until the PHP hub's record in the copy is "
                             "stale")
                time.sleep(wait)
        else:
            shutil.rmtree(os.path.join(self.work, "sqlite-state"), ignore_errors=True)
            self.mesh_tenant_column(True)
            try:
                # The PHP hub of php-mesh.py writes no Icinga RRD files, so it has no metric
                # store of its own.
                imported = self.hub_cli(mode, "import", self.php_path, "--no-php-store")
            finally:
                self.mesh_tenant_column(False)
            self.check("sqlite: the shadow hub imports the PHP hub's database",
                       imported.returncode == 0, imported.stdout.strip()[-300:]
                       + imported.stderr.strip()[-300:])
        self.start_hub(mode)
        for node in EDGES:
            self.enroll(mode, node)
            self.start_node(node)
        baseline.wait_for(lambda: all(self.mesh.position(n)[0] not in (None, "0-0")
                                      for n in EDGES), self.args.poll,
                          "the PHP hub reading both streams")

    def copy(self):
        user = getpass.getuser()
        self.mesh.sql(f"DROP DATABASE IF EXISTS {COPY}; CREATE DATABASE {COPY} "
                      "CHARACTER SET utf8mb4 COLLATE utf8mb4_bin")
        dump = subprocess.Popen(["mariadb-dump", "--no-defaults", "-S", self.mesh.db, "-u", user,
                                 "--single-transaction", "imedge"], stdout=subprocess.PIPE)
        subprocess.run(["mariadb", "--no-defaults", "-S", self.mesh.db, "-u", user, COPY],
                       stdin=dump.stdout, check=True)
        dump.stdout.close()
        if dump.wait() != 0:
            sys.exit("mariadb-dump failed")
        copied = time.monotonic()
        shadow.Php.tenant_column(self.mesh, COPY, True)
        return copied

    def mesh_tenant_column(self, present):
        shadow.Php.tenant_column(self.mesh, "imedge", present)

    # Icinga Web 2.

    def serve_web(self):
        web_dir = os.path.join(REPO, ".scratch", "icingaweb2")
        if not os.path.exists(os.path.join(web_dir, "stop-loop.php")):
            sys.exit(f"Icinga Web 2 is not installed: bash bench/icingaweb2.sh install {web_dir}")
        shutil.rmtree(os.path.join(web_dir, f"etc-{WEB_NAME}"), ignore_errors=True)
        self.bench.processes.start(
            ["bash", os.path.join(REPO, "bench", "icingaweb2.sh"), "serve", web_dir, WEB_NAME,
             str(WEB_PORT), self.mesh.control, self.mesh.db],
            os.path.join(self.work, "icingaweb2.log"))
        self.web = rust_hub.Web(self.work)
        self.web.base = f"http://127.0.0.1:{WEB_PORT}/"
        baseline.wait_for(lambda: self.web.page("authentication/login")[0] is not None, 60,
                          "Icinga Web 2")

    def views(self, when):
        if self.web is None:
            return
        names = [edge["name"] for edge in EDGES.values()]
        target = next(iter(next(iter(EDGES.values()))["targets"]))
        for path, texts in (("imedge/nodes", names), (f"imedge/snmp/device?uuid={target}", [])):
            shown, ok = self.web.view(path, texts)
            self.check(f"Icinga Web 2 {when}: {path}", ok, shown)

    def store_through_the_form(self):
        if self.web is None:
            return
        host, port = FORM_TARGET.rsplit(":", 1)
        node = next(iter(EDGES))
        status, body = self.web.submit("imedge/snmp/device", {
            "ip_address": host, "snmp_port": port,
            "credential_uuid": format_uuid(hub_rows.MESH_CREDENTIAL), "datanode_uuid": node,
            "lifecycle_uuid": format_uuid(hub_rows.MESH_LIFECYCLE),
            "environment_uuid": format_uuid(hub_rows.MESH_ENVIRONMENT), "label": "form target"})
        stored = len(self.mesh.targets()) > sum(len(e["targets"]) for e in EDGES.values())
        errors = [e for e in rust_hub.WEB_ERRORS if e in (body if isinstance(body, str) else "")]
        self.check("Icinga Web 2 after the switch: the form stores a target",
                   stored and not errors, {"status": status, "errors": errors})

    # The switch and the rollback.

    def switch(self, mode):
        baseline.log(f"{mode}: waiting for the rows and RRD files of every target")
        baseline.wait_for(lambda: all(n in self.nodes and baseline.alive(self.nodes[n], "an edge")
                                      for n in EDGES) and self.has_rows()
                          and all(self.rrd_files().values()), self.args.poll,
                          "rows of every target at the PHP hub and RRD files at the edges")
        window = self.window_with_values()
        baseline.log(f"{mode}: the switch")
        before = {node: self.followed(node) for node in EDGES}
        counts, files = self.mesh.counts(), self.rrd_files()
        kept = self.kept_values(window)
        if mode == "sqlite":
            issued = self.hub_cli(mode, "token", "issue", "default", "read")
            self.check("sqlite: a token of the shadow hub", issued.returncode == 0,
                       issued.stderr.strip()[-200:])
            with open(os.path.join(self.work, "sqlite-state", "api-tokens"), "rb") as handle:
                tokens = handle.read()
        hub_socket = os.path.join(self.work, "hub.sock")
        start = [*self.script, "hub-start", self.state, self.args.hub_binary,
                 self.hub_path(mode), os.path.join(self.work, f"hub-{mode}.log")]
        if mode == "mysql":
            start.append(hub_socket)
        positions = Sampler(lambda: {node: self.read_on(mode, node)[0] for node in EDGES})
        pages = Sampler(lambda: self.web.view("imedge/nodes")[0]) \
            if mode == "mysql" and self.web is not None else None
        self.mesh_tenant_column(True)
        try:
            ran = subprocess.run(
                [self.args.hub_binary, "switch", self.php_path, "--config", self.hub_path(mode),
                 "--php-home", self.mesh.home, "--php-listener", self.mesh.listener,
                 "--edge-config", os.path.join(self.work, "no-edge-beside.toml"),
                 "--tmpfiles", os.path.join(self.work, "tmpfiles.conf"),
                 "--socket-unit", os.path.join(self.work, "imedge-hub.socket"),
                 "--stop-php", self.command("php-stop", self.state, self.mesh.db,
                                             os.environ["IMEDGE_MESH_PHP"]),
                 "--start-php", self.command("php-start", self.state),
                 "--stop-hub", self.command("hub-stop", self.state),
                 "--start-hub", " ".join(f"'{w}'" for w in start),
                 "--apply-tmpfiles", "true",
                 "--enable-socket", f"sudo -n ln -sfn '{hub_socket}' {NODE_SOCKET}",
                 "--disable-socket", "true",
                 "--restore-tmpfiles", f"sudo -n ln -sfn '{self.mesh.control}' {NODE_SOCKET}",
                 "--take-store", "true", "--give-store", "true"],
                capture_output=True, text=True, check=False)
        finally:
            self.mesh_tenant_column(False)
        switched = time.time()
        print(ran.stdout + ran.stderr, flush=True)
        self.check(f"{mode}: the switch succeeds", ran.returncode == 0,
                   ran.stderr.strip()[-400:])
        if ran.returncode != 0:
            sys.exit(f"{mode}: the switch failed; the steps after it cannot run")
        stopped = {node: self.mesh.position(node) for node in EDGES}
        self.check(f"{mode}: the PHP hub is stopped", not self.mesh.fresh_php(),
                   self.mesh.records() if self.mesh.fresh_php() else "")
        host, port = self.mesh.listener.rsplit(":", 1)
        self.check(f"{mode}: nothing accepts connections on the PHP hub's listener",
                   not port_open(host, int(port)))
        if mode == "mysql":
            baseline.wait_for(lambda: os.path.exists(hub_socket), 60, "the hub's socket")
            if pages is not None:
                self.during_the_switch(pages.stop())
            self.views("right after the switch")
        else:
            with open(os.path.join(self.work, "sqlite-state", "api-tokens"), "rb") as handle:
                self.check("sqlite: the switch keeps the token file", handle.read() == tokens)
        time.sleep(10)
        self.check(f"{mode}: no edge node changes its followed hub before `imedge hub follow`",
                   {node: self.followed(node) for node in EDGES} == before,
                   {"before": before})
        for node in EDGES:
            ok, said = self.follow(node, HUBS[mode])
            self.check(f"{mode}: {EDGES[node]['name']} follows the hub", ok, said)
        baseline.wait_for(lambda: all(self.followed(n) == HUBS[mode] for n in EDGES), 60,
                          "both edge nodes following the hub")
        self.streams_on(mode, stopped)
        self.positions_go_on(mode, stopped,
                             [s for t, s in positions.stop() if t >= switched])
        if mode == "mysql":
            self.views("after the switch")
            self.store_through_the_form()
        after = self.mesh.counts()
        self.check(f"{mode}: no row of before is lost",
                   all(after[t] >= counts[t] for t in counts), {"before": counts, "after": after})
        now = self.rrd_files()
        self.check(f"{mode}: no RRD file of before is lost",
                   all(now[n] >= files[n] for n in files), {"before": files, "after": now})
        lost = lost_values(kept, self.kept_values(window, kept["files"]))
        self.check(f"{mode}: the rows and the sampled RRD values of before are kept, value for "
                   "value", not lost and len(kept["files"]) == 2 * len(EDGES),
                   lost or {"rows of targets": len(kept["rows"]),
                            "values of RRD files": {p[len(self.work):]: len(v)
                                                    for p, v in kept["files"].items()}})

    def during_the_switch(self, samples):
        """Icinga Web 2 while no hub runs: between the PHP hub's stop and the hub's start, each
        page of the node list arrives, without an error of PHP."""
        state = state_of(self.state)
        stopped, started = state.get("php_stopped"), state.get("hub_started")
        inside = [shown for at, shown in samples
                  if stopped and started and stopped <= at <= started + 1]
        fatal = [shown for shown in inside
                 if not isinstance(shown, dict) or shown["status"] is None
                 or any(e in ("Fatal error", "Uncaught") for e in shown["errors"])]
        self.check("Icinga Web 2 during the switch, between the PHP hub's stop and the hub's "
                   "start: imedge/nodes answers each time, without an error of PHP",
                   inside and not fatal,
                   {"seconds without a hub": round(started - stopped, 1) if inside else None,
                    "pages": len(inside), "failed": fatal,
                    "pages that show both nodes": sum(1 for shown in inside
                                                      if isinstance(shown, dict)
                                                      and shown["status"] == 200
                                                      and not shown["errors"])})

    def read_on(self, mode, node):
        """The position up to which the hub of `mode` wrote the stream of `node`, and its error."""
        if mode == "mysql":
            return self.mesh.position(node)
        shown = self.hub_cli(mode, "stream", node).stdout
        at = shown.split("written up to ", 1)[1].split(",")[0] if "written up" in shown else None
        return at, "" if "flowing" in shown else shown

    def streams_on(self, mode, stopped):
        """Each node's stream goes on at the hub from the position the PHP hub stored."""
        deadline = time.monotonic() + self.args.poll
        while True:
            now = {node: self.read_on(mode, node) for node in EDGES}
            if all(position_key(now[n][0]) > position_key(stopped[n][0]) and now[n][1] == ""
                   for n in EDGES) or time.monotonic() > deadline:
                break
            time.sleep(5)
        self.check(f"{mode}: the hub reads each stream on from the PHP hub's position, "
                   "without an error",
                   all(position_key(now[n][0]) > position_key(stopped[n][0]) and now[n][1] == ""
                       for n in EDGES), {"stopped": stopped, "now": now})

    def positions_go_on(self, mode, stopped, samples):
        """The positions the hub stored, sampled every second from the switch on, start at the
        PHP hub's and go on from it without a step back: the hub asks from no position below the
        PHP hub's. The node's local socket shows the stream as the PHP hub reads it
        (`node.getDbStream`), not each entry the hub link carries, so the positions are not
        matched entry by entry."""
        found = {}
        for node in EDGES:
            seen = [s[node] for s in samples if isinstance(s, dict) and s.get(node)]
            keys = [position_key(p) for p in seen]
            floor = position_key(stopped[node][0])
            above = sorted({p for p in seen if position_key(p) > floor}, key=position_key)
            found[EDGES[node]["name"]] = {
                "samples": len(seen), "first": seen[0] if seen else None,
                "below the PHP hub's": [p for p in seen if position_key(p) < floor],
                "a step back": any(a > b for a, b in zip(keys, keys[1:])),
                "positions above": len(above)}
        self.check(f"{mode}: the positions the hub stores start at the PHP hub's and go on "
                   "without a step back",
                   all(f["samples"] and f["first"] == stopped[node][0] and f["positions above"]
                       and not f["below the PHP hub's"] and not f["a step back"]
                       for node, f in zip(EDGES, found.values())), found)

    def roll_back(self, mode):
        baseline.log(f"{mode}: the rollback")
        before = {node: self.followed(node) for node in EDGES}
        hub_positions = {node: self.mesh.position(node) for node in EDGES}
        ran = subprocess.run(
            ["bash", os.path.join(REPO, "packaging", "imedge-hub-rollback.sh"),
             "--config", self.hub_path(mode), "--give-store", "true",
             "--tmpfiles", os.path.join(self.work, "tmpfiles.conf"),
             "--socket-unit", os.path.join(self.work, "imedge-hub.socket"),
             "--aside", os.path.join(self.work, f"rolled-back-{mode}"),
             "--stop-hub", self.command("hub-stop", self.state),
             "--apply-tmpfiles", f"sudo -n ln -sfn '{self.mesh.control}' {NODE_SOCKET}",
             "--start-php", self.command("php-start", self.state)],
            capture_output=True, text=True, check=False)
        self.check(f"{mode}: the rollback succeeds", ran.returncode == 0, ran.stderr.strip()[-400:])
        baseline.wait_for(self.mesh.fresh_php, 120, "the PHP hub's record")
        baseline.wait_for(lambda: os.path.exists(self.mesh.control), 120, "the PHP hub's socket")
        if mode == "mysql":
            self.check("mysql: the PHP hub's database keeps the hub's rows",
                       bool(self.mesh.sql(f"SELECT 1 FROM datanode WHERE uuid = "
                                          f"{hexed(HUBS[mode])}")))
            self.views("right after the rollback")
        time.sleep(10)
        self.check(f"{mode}: no edge node changes its followed hub before `imedge hub follow`",
                   {node: self.followed(node) for node in EDGES} == before, before)
        for node in EDGES:
            ok, said = self.follow(node, self.mesh.uuid)
            self.check(f"{mode}: {EDGES[node]['name']} follows the PHP hub again", ok, said)
        baseline.wait_for(lambda: all(self.followed(n) in (self.mesh.uuid, "php-hub")
                                      for n in EDGES), 60, "both edge nodes following the PHP hub")
        deadline = time.monotonic() + self.args.poll
        while True:
            now = {node: self.mesh.position(node) for node in EDGES}
            if all(position_key(now[n][0]) > position_key(hub_positions[n][0]) and now[n][1] == ""
                   for n in EDGES) or time.monotonic() > deadline:
                break
            time.sleep(5)
        self.check(f"{mode}: the PHP hub reads each stream on, without an error",
                   all(position_key(now[n][0]) > position_key(hub_positions[n][0])
                       and now[n][1] == "" for n in EDGES),
                   {"at the rollback": hub_positions, "now": now})
        if mode == "mysql":
            self.views("after the rollback")


def fetched(path, window):
    """The values of the RRD file `path` in `window`, by time and data source, through the
    edge node's rrdcached, which writes what it holds first; unknown ones left out."""
    daemon = os.path.join(path.split("/rrdcached/data/", 1)[0], "rrdcached", "rrdcached.sock")
    shown = subprocess.run(["rrdtool", "fetch", path, "AVERAGE", "-s", str(window[0]), "-e",
                            str(window[1]), "--daemon", f"unix:{daemon}"],
                           capture_output=True, text=True, check=False)
    values = {}
    for line in shown.stdout.splitlines():
        if ":" not in line:
            continue
        at, row = line.split(":", 1)
        for index, value in enumerate(row.split()):
            if value.lower() not in ("nan", "-nan"):
                values[f"{at.strip()}/{index}"] = value
    return values


def lost_values(before, after):
    """What of `before` (`Run.kept_values`) `after` no longer holds, or holds otherwise."""
    lost = {}
    for target, tables in before["rows"].items():
        for table, rows in tables.items():
            gone = [row for row in rows if row not in after["rows"][target][table]]
            if gone:
                lost[f"{target} {table}"] = {"before, not after": gone}
    for path, values in before["files"].items():
        changed = {k: (v, after["files"][path].get(k)) for k, v in values.items()
                   if after["files"][path].get(k) != v}
        if changed:
            lost[path] = changed
    return lost


class Sampler:
    """Calls `read` every second on a thread of its own, each answer kept with its time."""

    def __init__(self, read):
        self.read, self.samples = read, []
        self.stopping = threading.Event()
        self.thread = threading.Thread(target=self.loop, daemon=True)
        self.thread.start()

    def loop(self):
        while not self.stopping.is_set():
            try:
                self.samples.append((time.time(), self.read()))
            except Exception as error:  # noqa: BLE001 - a sample that fails is kept as such
                self.samples.append((time.time(), f"failed: {error}"))
            self.stopping.wait(1)

    def stop(self):
        self.stopping.set()
        self.thread.join(120)
        return self.samples


def format_uuid(hexed_text):
    h = hexed_text.replace("-", "")
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"


def port_open(host, port):
    import socket as socketlib
    try:
        socketlib.create_connection((host, port), timeout=1).close()
        return True
    except OSError:
        return False


def baseline_free_address():
    import socket as socketlib
    with socketlib.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return f"127.0.0.1:{probe.getsockname()[1]}"


def build(args):
    if args.binary is None:
        subprocess.run(["cargo", "build", "-q", "-p", "imedge-node"], cwd=REPO, check=True)
        args.binary = os.path.join(target_dir(), "debug", "imedge")
    if args.hub_binary is None:
        subprocess.run(["cargo", "build", "-q", "-p", "imedge-hub", "--features", "mysql"],
                       cwd=REPO, check=True)
        args.hub_binary = os.path.join(target_dir(), "debug", "imedge-hub")


def target_dir():
    return os.environ.get("CARGO_TARGET_DIR", os.path.join(REPO, "target"))


def main():
    if len(sys.argv) > 1 and sys.argv[1] in ("php-stop", "php-start", "hub-start", "hub-stop"):
        verb, rest = sys.argv[1], sys.argv[2:]
        {"php-stop": php_stop, "php-start": php_start, "hub-start": hub_start,
         "hub-stop": hub_stop}[verb](*rest)
        return
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--workdir", default="/var/tmp/imedge-switch-hub")
    parser.add_argument("--binary", help="the edge node's program imedge")
    parser.add_argument("--hub-binary", help="an imedge-hub built with the Cargo feature mysql")
    parser.add_argument("--poll", type=int, default=300,
                        help="seconds to wait for a stream to go on at a hub")
    parser.add_argument("--mode", choices=("mysql", "sqlite", "both"), default="both")
    parser.add_argument("--no-web", action="store_true", help="leave Icinga Web 2 out")
    args = parser.parse_args()
    build(args)
    if os.path.exists(args.workdir):
        if not os.path.exists(os.path.join(args.workdir, baseline.MARKER)):
            sys.exit(f"{args.workdir} exists and is not a working directory of the harness")
        shutil.rmtree(args.workdir)
    os.makedirs(args.workdir)
    open(os.path.join(args.workdir, baseline.MARKER), "w", encoding="ascii").close()
    found_links = rust_hub.links()
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(1))
    mesh = Mesh(args.workdir)
    bench = baseline.Bench(argparse.Namespace(walk=WALK, simulators=1), args.workdir)
    run = Run(args, bench, mesh)
    try:
        bench.start_simulators([a for e in EDGES.values() for a in e["targets"].values()])
        mesh.assign()
        for node in EDGES:
            run.write_node(node)
            rust_node.join_the_hub(args.binary, run.node_path(node))
        modes = ("mysql", "sqlite") if args.mode == "both" else (args.mode,)
        for mode in modes:
            run.shadow(mode)
            if mode == "mysql" and not args.no_web:
                link_socket(mesh.control)
                run.serve_web()
                run.views("before the switch")
            run.switch(mode)
            run.roll_back(mode)
            hub_stop(run.state)
    except BaseException:
        run.ok = False
        raise
    finally:
        bench.processes.stop_all()
        hub_stop(run.state)
        baseline.reap(args.workdir, grace=10)
        rust_hub.put_back(found_links)
        time.sleep(5)
        try:
            shadow.Php.tenant_column(mesh, "imedge", False)
            mesh.remove()
            mesh.sql(f"DROP DATABASE IF EXISTS {COPY}")
        except subprocess.CalledProcessError as error:
            print(f"the rows of the run stay: {error}", flush=True)
        mesh.stop(run.state)
        with open(os.path.join(args.workdir, "report.json"), "w", encoding="utf-8") as handle:
            json.dump(run.report, handle, indent=1, ensure_ascii=False)
        print(f"report: {os.path.join(args.workdir, 'report.json')}; "
              f"{'every step holds' if run.ok else 'A STEP FAILED'}", flush=True)
    sys.exit(0 if run.ok else 1)


hub_rows = module("hub_rows", "hub-rows.py")
rust_node = module("rust_node", "rust-node.py")
rust_hub = module("rust_hub", "rust-hub.py")
shadow = module("shadow_hub", "shadow-hub.py")

if __name__ == "__main__":
    main()
