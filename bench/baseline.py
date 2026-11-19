"""Measures the baseline of the PHP node: every figure of Q-1 on this machine.

    python3 bench/baseline.py run [options]      one run, writes a JSON and a Markdown report
    python3 bench/baseline.py compare A B        the deviation of each figure of B from A

`scripts/bench-baseline.sh` is the one command an operator runs. A run, all inside the Dev
Container as processes (OPS-rust-devcontainer-image §3, §5):

1. fetches the PHP node at the commits of `bench/php-node.json` into a gitignored cache;
2. starts MariaDB with the central schema, snmpsim with the device data, and the PHP node with
   its snmp, metrics, and inventory features, the node's Redis instances and rrdcached;
3. raises the number of targets step by step until the node saturates, and measures at each
   step the scenario executions, their duration, the RRD updates rrdcached received, the rows
   the probe targets changed in the central database, and the resources every process used;
4. runs a discovery of a /16 and a backlog of changes through the ingest of the central database;
5. derives each figure of Q-1 with the resource that limited it (`bench/analysis.py`).
"""

# LICENSE-PENDING(im-edge/node@65f829b): interface — the home directory layout, IMEDGE_SOCKET, the worker binary path, and the node.* methods
# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the snmp.* methods, the credential and target formats, the metricStore setting, the scheduled scenarios and their intervals, and the discovery seed format and pacing
# LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — metrics.createStore, the store named snmp, and the rrdcached socket of a store
# LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the dsn settings, the central schema and its migration record, and the entries of the db-stream ingest

import argparse
import bisect
import datetime
import getpass
import json
import os
import platform
import re
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import analysis  # noqa: E402
import phpnode  # noqa: E402
import sampledata  # noqa: E402

REPO = os.path.dirname(HERE)
CACHE = os.path.join(REPO, ".scratch", "bench", "php")
TICK = os.sysconf("SC_CLK_TCK")
PAGE = os.sysconf("SC_PAGE_SIZE")
NAMESPACE = uuid.UUID("6f1e0b3c-2d6a-4f0e-9a51-7c1d1b0e5a10")
SIM_BASE_PORT = 20000
DISCOVERY_RANGE = "127.200.0-255.0-255"
# Cores that processes outside the benchmark may use before a run counts as disturbed.
QUIET_CORES = 0.5
DISCOVERY_RESPONDERS = 254
DISCOVERY_GENERATOR = "IMEdge\\IpListGenerator\\NediStyleSeedFileGenerator"
# The scenarios the scheduler of the PHP node runs at the pinned commit (an allow-list in
# SnmpScenarioScheduler::addScenario); the others of scenarios.json never run.
SCHEDULED = ("interfaceTraffic", "interfaceError", "interfacePacket", "interfaceStatus",
             "sysInfo", "entity", "entityIfMap", "interfaceConfig", "sensors")


def log(message):
    print(f"[{time.strftime('%H:%M:%S')}] {message}", flush=True)


# --- the PHP node checkout -------------------------------------------------------------------

def fetch_php_node():
    """Clones each repository at its pinned commit and installs its Composer dependencies."""
    with open(os.path.join(HERE, "php-node.json"), encoding="utf-8") as handle:
        pins = json.load(handle)
    os.makedirs(CACHE, exist_ok=True)
    resolved = {}
    for name, commit in pins["repositories"].items():
        path = os.path.join(CACHE, name)
        if not os.path.isdir(os.path.join(path, ".git")):
            log(f"cloning {name}")
            subprocess.run(["git", "clone", "-q", pins["url"].format(name=name), path], check=True)
        head = subprocess.run(["git", "-C", path, "rev-parse", "HEAD"], check=True,
                              capture_output=True, text=True).stdout.strip()
        if head != commit:
            subprocess.run(["git", "-C", path, "fetch", "-q", "origin"], check=True)
            subprocess.run(["git", "-C", path, "checkout", "-q", commit], check=True)
        if not os.path.isfile(os.path.join(path, "vendor", "autoload.php")):
            log(f"composer install in {name}")
            subprocess.run(["composer", "install", "--no-dev", "--no-interaction", "-q"],
                           cwd=path, check=True)
        resolved[name] = {"commit": commit, "packages": composer_packages(path)}
    return resolved


def composer_packages(path):
    installed = os.path.join(path, "vendor", "composer", "installed.json")
    try:
        with open(installed, encoding="utf-8") as handle:
            data = json.load(handle)
    except OSError:
        return {}
    packages = data["packages"] if isinstance(data, dict) else data
    return {p["name"]: p.get("version") for p in packages if p["name"].startswith("imedge/")}


# --- processes --------------------------------------------------------------------------------

class Processes:
    """The processes a run starts; each in a session of its own, stopped at the end."""

    def __init__(self):
        self.started = []

    def start(self, args, log_path, env=None, cwd=None, sudo=False):
        handle = open(log_path, "ab")
        process = subprocess.Popen(args, stdout=handle, stderr=subprocess.STDOUT, env=env,
                                   cwd=cwd, start_new_session=True, stdin=subprocess.DEVNULL)
        handle.close()
        self.started.append((process, sudo))
        return process

    def stop(self, process, sudo=False, timeout=30):
        if process.poll() is not None:
            return
        try:
            if sudo:
                subprocess.run(["sudo", "-n", "kill", "-TERM", f"-{process.pid}"], check=False)
            else:
                os.killpg(process.pid, signal.SIGTERM)
        except ProcessLookupError:
            return
        try:
            process.wait(timeout)
        except subprocess.TimeoutExpired:
            if sudo:
                subprocess.run(["sudo", "-n", "kill", "-KILL", f"-{process.pid}"], check=False)
            else:
                os.killpg(process.pid, signal.SIGKILL)
            process.wait(10)

    def stop_all(self):
        for process, sudo in reversed(self.started):
            self.stop(process, sudo)
        self.started = []


def reap(workdir):
    """Stops what outlived its session, such as a Redis the PHP node started in a session of
    its own: every process of this user whose command line names the working directory. Each
    gets SIGTERM, then SIGKILL: a Redis whose directory is gone refuses to stop on SIGTERM, as
    its final save fails."""
    mine = os.getuid()
    for signal_number in (signal.SIGTERM, signal.SIGKILL):
        found = False
        for name in os.listdir("/proc"):
            if not name.isdigit() or int(name) == os.getpid():
                continue
            try:
                if os.stat(f"/proc/{name}").st_uid != mine:
                    continue
                with open(f"/proc/{name}/cmdline", "rb") as handle:
                    if workdir.encode() not in handle.read():
                        continue
                os.kill(int(name), signal_number)
                found = True
            except (OSError, ProcessLookupError):
                continue
        if not found:
            return
        time.sleep(3)


def alive(process, what):
    if process.poll() is not None:
        raise RuntimeError(f"{what} exited with {process.returncode}; see its log")
    return True


def wait_for(predicate, timeout, what):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.2)
    raise RuntimeError(f"timed out after {timeout}s waiting for {what}")


# --- resource accounting ----------------------------------------------------------------------

def cpu_ticks(pid):
    try:
        with open(f"/proc/{pid}/stat", encoding="ascii", errors="replace") as handle:
            fields = handle.read().rsplit(")", 1)[1].split()
        return int(fields[11]) + int(fields[12])
    except (OSError, IndexError):
        return None


def process_name(pid):
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as handle:
            args = handle.read().split(b"\0")
        name = args[0].decode(errors="replace")
        if name.startswith("IMEdgeNode"):
            return name
        return os.path.basename(name) + (" " + args[1].decode(errors="replace")[:40]
                                          if len(args) > 1 and name.endswith("python") else "")
    except OSError:
        return str(pid)


def pss_kib(pid):
    try:
        with open(f"/proc/{pid}/smaps_rollup", encoding="ascii") as handle:
            for line in handle:
                if line.startswith("Pss:"):
                    return int(line.split()[1])
    except OSError:
        pass
    return 0


def machine_ticks():
    with open("/proc/stat", encoding="ascii") as handle:
        values = [int(v) for v in handle.readline().split()[1:]]
    idle = values[3] + values[4]
    return sum(values), idle


def io_stall_us():
    try:
        with open("/proc/pressure/io", encoding="ascii") as handle:
            some = handle.readline().split()
        return int(some[4].split("=")[1])
    except (OSError, IndexError):
        return 0


def udp_drops():
    with open("/proc/net/snmp", encoding="ascii") as handle:
        lines = [line.split() for line in handle if line.startswith("Udp:")]
    header, values = lines[0], lines[1]
    data = dict(zip(header[1:], (int(v) for v in values[1:])))
    return data.get("RcvbufErrors", 0) + data.get("SndbufErrors", 0)


def udp_socket_drops():
    """Datagrams dropped per UDP socket inode, from /proc/net/udp and udp6."""
    drops = {}
    for path in ("/proc/net/udp", "/proc/net/udp6"):
        try:
            with open(path, encoding="ascii") as handle:
                next(handle)
                for line in handle:
                    fields = line.split()
                    drops[int(fields[9])] = int(fields[-1])
        except OSError:
            continue
    return drops


def socket_inodes(pid):
    inodes = set()
    try:
        for fd in os.listdir(f"/proc/{pid}/fd"):
            try:
                target = os.readlink(f"/proc/{pid}/fd/{fd}")
            except OSError:
                continue
            if target.startswith("socket:["):
                inodes.add(int(target[8:-1]))
    except OSError:
        pass
    return inodes


class Usage:
    """Resource usage of process groups over a window, from two snapshots."""

    def __init__(self, groups):
        self.groups = groups  # name -> function returning pids

    def snapshot(self):
        per_group, owners = {}, {}
        for name, pids in self.groups.items():
            listed = pids()
            per_group[name] = {pid: cpu_ticks(pid) for pid in listed}
            for pid in listed:
                for inode in socket_inodes(pid):
                    owners[inode] = name
        socket_drops = {}
        for inode, count in udp_socket_drops().items():
            group = owners.get(inode, "other")
            socket_drops[group] = socket_drops.get(group, 0) + count
        return {"time": time.monotonic(), "groups": per_group, "machine": machine_ticks(),
                "io": io_stall_us(), "udp": udp_drops(), "socket_drops": socket_drops}

    @staticmethod
    def between(first, last):
        seconds = last["time"] - first["time"]
        result = {"seconds": seconds}
        for name, after in last["groups"].items():
            before = first["groups"].get(name, {})
            busiest, busiest_pid, total = 0.0, None, 0.0
            for pid, ticks in after.items():
                if ticks is None or before.get(pid) is None:
                    continue
                share = (ticks - before[pid]) / TICK / seconds
                total += share
                if share > busiest:
                    busiest, busiest_pid = share, pid
            result[name] = {"cores": total, "busiest_core": busiest,
                            "busiest_process": process_name(busiest_pid) if busiest_pid else None}
        all_ticks = last["machine"][0] - first["machine"][0]
        idle = last["machine"][1] - first["machine"][1]
        result["machine_busy"] = 1 - idle / all_ticks if all_ticks else 0.0
        ours = sum(result[name]["cores"] for name in last["groups"])
        result["other_cores"] = max(0.0, result["machine_busy"] * (os.cpu_count() or 1) - ours)
        result["io_pressure"] = (last["io"] - first["io"]) / 1e6 / seconds
        result["udp_drops"] = last["udp"] - first["udp"]
        result["udp_drops_by_group"] = {
            group: count - first["socket_drops"].get(group, 0)
            for group, count in last["socket_drops"].items()
            if count - first["socket_drops"].get(group, 0) > 0}
        return result


def as_limit_input(usage, node_group="node"):
    by_group = usage.get("udp_drops_by_group", {})
    attributed = sum(by_group.get(g, 0) for g in ("node", "simulator", "database"))
    return {
        "node_busiest_core": usage[node_group]["busiest_core"],
        "node_busiest_process": usage[node_group]["busiest_process"],
        "simulator_busiest_core": usage["simulator"]["busiest_core"],
        "machine_busy": usage["machine_busy"],
        "io_pressure": usage["io_pressure"],
        "node_udp_drops": by_group.get("node", 0) + by_group.get("database", 0),
        "simulator_udp_drops": by_group.get("simulator", 0),
        "udp_drops": max(0, usage["udp_drops"] - attributed),
    }


# --- the services -----------------------------------------------------------------------------

class Bench:
    def __init__(self, args):
        self.args = args
        self.work = os.path.abspath(args.workdir)
        self.processes = Processes()
        self.db_user = getpass.getuser()
        self.home = os.path.join(self.work, "home")
        self.control = os.path.join(self.home, "node.sock")
        self.node = None
        self.simulators = []
        self.node_uuid = None
        self.php = os.path.join(CACHE, "node", "bin", "imedge")
        self.credentials = {name: str(uuid.uuid5(NAMESPACE, f"credential-{name}"))
                            for name in ("public", "probe")}

    # MariaDB, the central database.
    def start_mariadb(self):
        data = os.path.join(self.work, "mariadb")
        subprocess.run(["mariadb-install-db", f"--datadir={data}", "--skip-test-db",
                        "--auth-root-authentication-method=socket"], check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.db_socket = os.path.join(self.work, "mysql.sock")
        self.processes.start(["mariadbd", "--no-defaults", f"--datadir={data}",
                              f"--socket={self.db_socket}", "--skip-networking",
                              "--innodb-buffer-pool-size=1G"],
                             os.path.join(self.work, "mariadb.log"))
        wait_for(lambda: self.sql("SELECT 1", check=False) is not None, 60, "MariaDB")
        self.sql("CREATE DATABASE imedge CHARACTER SET utf8mb4; "
                 "CREATE USER imedge@localhost IDENTIFIED BY 'imedge'; "
                 "GRANT ALL ON imedge.* TO imedge@localhost;")
        with open(os.path.join(CACHE, "inventory-feature", "schema", "mysql.sql"), "rb") as schema:
            subprocess.run(self.mariadb_cmd("imedge"), stdin=schema, check=True)
        # mysql.sql already holds the column of migration 15 but records version 14, so the
        # node would fail applying 15 on start; recording it lets the node start cleanly.
        self.sql("INSERT IGNORE INTO schema_migration VALUES (15, 'inventory', NOW())", "imedge")
        # The probe targets answer sysLocation with the simulator's clock; the trigger notes
        # when the row changed, so latency = changed - answered.
        self.sql("""
CREATE TABLE bench_latency (answered_ms BIGINT NOT NULL, changed_ms BIGINT NOT NULL);
CREATE TRIGGER bench_latency_insert AFTER INSERT ON snmp_system_info FOR EACH ROW
  INSERT INTO bench_latency SELECT CAST(NEW.system_location AS UNSIGNED),
    ROUND(UNIX_TIMESTAMP(SYSDATE(3)) * 1000) FROM DUAL
  WHERE NEW.system_location REGEXP '^[0-9]{13}$';
CREATE TRIGGER bench_latency_update AFTER UPDATE ON snmp_system_info FOR EACH ROW
  INSERT INTO bench_latency SELECT CAST(NEW.system_location AS UNSIGNED),
    ROUND(UNIX_TIMESTAMP(SYSDATE(3)) * 1000) FROM DUAL
  WHERE NEW.system_location REGEXP '^[0-9]{13}$'
    AND NOT (OLD.system_location <=> NEW.system_location);
""", "imedge")

    def mariadb_cmd(self, database=None):
        cmd = ["mariadb", "--no-defaults", "-S", self.db_socket, "-u", self.db_user, "-N", "-B"]
        return cmd + ([database] if database else [])

    def sql(self, statement, database=None, check=True):
        result = subprocess.run(self.mariadb_cmd(database) + ["-e", statement],
                                capture_output=True, text=True)
        if result.returncode != 0:
            if check:
                raise RuntimeError(f"SQL failed: {result.stderr.strip()}")
            return None
        return [line.split("\t") for line in result.stdout.splitlines()]

    def db_status(self, names):
        rows = self.sql("SHOW GLOBAL STATUS WHERE Variable_name IN ("
                        + ",".join(f"'{n}'" for n in names) + ")")
        return {name: int(value) for name, value in rows}

    # snmpsim, the simulated devices.
    def start_simulators(self, endpoints):
        data = os.path.join(self.work, "sim", "data")
        os.makedirs(data, exist_ok=True)
        if self.args.walk:
            with open(self.args.walk, encoding="ascii") as handle:
                walk = [line.rstrip("\n") for line in handle if line.strip()]
            with open(os.path.join(data, "public.snmprec"), "w", encoding="ascii") as handle:
                handle.write("\n".join(walk) + "\n")
            probe = [line for line in walk if not line.startswith("1.3.6.1.2.1.1.6.0|")]
            probe.append("1.3.6.1.2.1.1.6.0|4:clock|")
            probe.sort(key=lambda line: tuple(int(p) for p in line.split("|")[0].split(".")))
            with open(os.path.join(data, "probe.snmprec"), "w", encoding="ascii") as handle:
                handle.write("\n".join(probe) + "\n")
        else:
            sampledata.write(os.path.join(data, "public.snmprec"), clock=False)
            sampledata.write(os.path.join(data, "probe.snmprec"), clock=True)
        count = self.args.simulators
        per_process = [[] for _ in range(count)]
        for index, endpoint in enumerate(endpoints):
            per_process[index % count].append(endpoint)
        for index, chunk in enumerate(per_process):
            if chunk:
                self.simulators.append(self.start_simulator(f"sim{index}", chunk))
        return self.simulators

    def snmpsim_args(self, name, endpoints):
        responder = shutil.which("snmpsim-command-responder")
        cache = os.path.join(self.work, "sim", f"cache-{name}")
        os.makedirs(cache, exist_ok=True)
        args = [responder,
                f"--data-dir={os.path.join(self.work, 'sim', 'data')}", f"--cache-dir={cache}",
                f"--variation-modules-dir={snmpsim_variation_dir(responder)}",
                f"--variation-modules-dir={os.path.join(HERE, 'snmpsim')}",
                "--log-level=error", "--logging-method=stderr"]
        args += [f"--agent-udpv4-endpoint={e}" for e in endpoints]
        return args
    def start_simulator(self, name, endpoints, sudo=False):
        args = self.snmpsim_args(name, endpoints)
        if sudo:
            args = ["sudo", "-n"] + args + [f"--process-user={getpass.getuser()}",
                                            f"--process-group={os.getgid()}"]
        process = self.processes.start(args, os.path.join(self.work, f"{name}.log"), sudo=sudo)
        host, port = endpoints[-1].rsplit(":", 1)
        wait_for(lambda: alive(process, name) and snmp_answers(host, int(port)), 300,
                 f"simulator {name}")
        return process

    # The PHP node.
    def node_env(self):
        env = dict(os.environ)
        env.update({"HOME": self.home, "IMEDGE_SOCKET": self.control, "_": self.php})
        return env

    def start_node(self):
        self.node = self.processes.start([self.php, "daemon"],
                                         os.path.join(self.work, "node.log"),
                                         env=self.node_env(), cwd=self.work)
        wait_for(lambda: alive(self.node, "the PHP node") and self.rpc_ok("node.getUuid"), 120,
                 "the PHP node")

    def stop_node(self):
        if self.node:
            self.processes.stop(self.node)
            self.processes.started = [p for p in self.processes.started if p[0] is not self.node]
            self.node = None

    def rpc_ok(self, method):
        try:
            self.rpc(method)
            return True
        except (OSError, phpnode.RpcError):
            return False

    def rpc(self, method, params=None):
        client = phpnode.ControlSocket(self.control)
        try:
            return client.request(method, params)
        finally:
            client.close()

    def rpc_when_ready(self, method, params=None, timeout=120):
        """Calls a method of a feature, waiting until the feature has registered it."""
        deadline = time.monotonic() + timeout
        while True:
            try:
                return self.rpc(method, params)
            except phpnode.RpcError as error:
                if "does not exist" not in str(error) or time.monotonic() > deadline:
                    raise
            time.sleep(0.5)

    def configure_node(self):
        features = os.path.join(self.home, ".imedge", "features-enabled")
        settings = os.path.join(self.home, ".imedge", "feature")
        os.makedirs(features, exist_ok=True)
        os.makedirs(settings, exist_ok=True)
        for name in ("snmp", "metrics", "inventory"):
            os.symlink(os.path.join(CACHE, f"{name}-feature"), os.path.join(features, name))
        with open(os.path.join(settings, "inventory.json"), "w", encoding="utf-8") as handle:
            json.dump({"dsn": f"mysql:unix_socket={self.db_socket};dbname=imedge",
                       "username": "imedge", "password": "imedge"}, handle)
        # The first start creates the metric store; the snmp feature reads its path at start.
        self.start_node()
        store = os.path.join(self.work, "metrics")
        # The metrics feature ships the measurements of a store named 'snmp'.
        self.rpc_when_ready("metrics.createStore", ["snmp", store])
        self.stop_node()
        with open(os.path.join(settings, "snmp.json"), "w", encoding="utf-8") as handle:
            json.dump({"metricStore": store}, handle)
        self.start_node()
        self.rrdcached = os.path.join(store, "rrdcached", "rrdcached.sock")
        wait_for(lambda: os.path.exists(self.rrdcached), 60, "rrdcached of the metric store")
        self.node_uuid = self.rpc("node.getUuid")
        self.rpc_when_ready("snmp.setCredentials", [[
            {"credential_uuid": self.credentials[name], "credential_name": name,
             "snmp_version": "2c", "security_name": name, "security_level": "noAuthNoPriv"}
            for name in ("public", "probe")]])

    def node_pids(self):
        return phpnode.process_tree(self.node.pid) if self.node else []

    def redis(self):
        return phpnode.Redis(os.path.join(self.home, "redis", "redis.sock"))

    def rrd_updates(self):
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.settimeout(10)
        sock.connect(self.rrdcached)
        sock.sendall(b"STATS\n")
        data = b""
        while True:
            chunk = sock.recv(65536)
            if not chunk:
                break
            data += chunk
            lines = data.decode().splitlines()
            if lines and lines[0].split()[0].isdigit() and len(lines) > int(lines[0].split()[0]):
                break
        sock.close()
        stats = dict(line.split(": ", 1) for line in data.decode().splitlines()[1:] if ": " in line)
        return int(stats["UpdatesReceived"])

    def rrd_files(self):
        count = 0
        for _root, _dirs, files in os.walk(os.path.join(self.work, "metrics", "rrdcached",
                                                        "data")):
            count += sum(1 for f in files if f.endswith(".rrd"))
        return count

    def set_targets(self, count):
        """Known targets 0..count-1; every twentieth (at least five) is a probe."""
        probes = set(range(0, count, max(1, min(20, count // 5))))
        targets = {}
        for index in range(count):
            identifier = str(uuid.uuid5(NAMESPACE, f"target-{index}"))
            credential = self.credentials["probe" if index in probes else "public"]
            targets[identifier] = {"identifier": identifier,
                                   "address": f"127.0.0.1:{SIM_BASE_PORT + index}",
                                   "credentialUuid": credential}
        self.rpc("snmp.setKnownTargets", [targets])
        return list(targets)

    def failures_in_log(self, offset):
        path = os.path.join(self.work, "node.log")
        with open(path, "rb") as handle:
            handle.seek(offset)
            data = handle.read()
        return len(re.findall(rb"Polling \S+ on \S+ failed", data)), offset + len(data)

    def log_size(self):
        return os.path.getsize(os.path.join(self.work, "node.log"))


def snmpsim_variation_dir(responder):
    """The variation modules snmpsim ships; naming a directory of our own replaces its default
    search path, so both are named."""
    with open(responder, encoding="utf-8") as handle:
        interpreter = handle.readline()[2:].strip()
    return subprocess.run([interpreter, "-c", "import os, snmpsim; "
                           "print(os.path.join(os.path.dirname(snmpsim.__file__), 'variation'))"], check=True,
                          capture_output=True, text=True).stdout.strip()


def snmp_answers(host, port):
    result = subprocess.run(["snmpget", "-v2c", "-c", "public", "-t", "1", "-r", "0",
                             f"{host}:{port}", "1.3.6.1.2.1.1.5.0"], capture_output=True)
    return result.returncode == 0


class ResultStream(threading.Thread):
    """Follows `snmp:result` and keeps (stored at ms, scenario, duration s) per execution."""

    DURATION = re.compile(rb'"duration":(\d+)')

    def __init__(self, bench):
        super().__init__(daemon=True)
        self.bench = bench
        self.lock = threading.Lock()
        self.entries = []
        self.stopping = False

    def run(self):
        redis = self.bench.redis()
        last = b"$"
        while not self.stopping:
            try:
                answer = redis.command("XREAD", "COUNT", 10000, "BLOCK", 500, "STREAMS",
                                       "snmp:result", last)
            except (OSError, phpnode.RpcError):
                if self.stopping:
                    break
                raise
            if not answer:
                continue
            batch = []
            for entry_id, fields in answer[0][1]:
                last = entry_id
                data = dict(zip(fields[0::2], fields[1::2]))
                match = self.DURATION.search(data.get(b"response", b""))
                batch.append((int(entry_id.split(b"-")[0]), data.get(b"scenario", b"").decode(),
                              int(match.group(1)) / 1e9 if match else None))
            with self.lock:
                self.entries.extend(batch)
        redis.close()

    def window(self, start_ms, end_ms):
        with self.lock:
            return [e for e in self.entries if start_ms <= e[0] < end_ms]

    def forget_before(self, ms):
        with self.lock:
            self.entries = [e for e in self.entries if e[0] >= ms]


def scenario_intervals():
    with open(os.path.join(CACHE, "snmp-feature", "data", "scenarios.json"),
              encoding="utf-8") as handle:
        scenarios = json.load(handle)
    chosen = [s for s in scenarios if s["name"] in SCHEDULED]
    return chosen


# --- the phases -------------------------------------------------------------------------------

def measure_step(bench, stream, usage, targets, intervals, per_target):
    """One step of the ramp. `per_target` is the RRD updates per second and target of the first
    step, or None at the first step."""
    log(f"step: {targets} targets")
    files_before = bench.rrd_files()
    try:
        bench.set_targets(targets)
    except (OSError, phpnode.RpcError) as error:
        log(f"  the node did not take {targets} targets: {error}")
        return None
    began = time.monotonic()
    time.sleep(bench.args.warmup)
    # The node creates an RRD file for each new measured instance before it stores its
    # measurements; the step settles once the count of files stops growing.
    files, settled = bench.rrd_files(), False
    while time.monotonic() - began < bench.args.max_warmup:
        time.sleep(10)
        now = bench.rrd_files()
        if now - files <= max(10, files // 200):
            settled = True
            break
        files = now
    warmup_s = time.monotonic() - began
    creation_rate = (bench.rrd_files() - files_before) / warmup_s
    _failures, offset = bench.failures_in_log(bench.log_size())
    rrd_before = bench.rrd_updates()
    first = usage.snapshot()
    start_ms = int(time.time() * 1000)
    time.sleep(bench.args.window)
    end_ms = int(time.time() * 1000)
    last = usage.snapshot()
    rrd_after = bench.rrd_updates()
    failures, _ = bench.failures_in_log(offset)
    entries = stream.window(start_ms, end_ms)
    stream.forget_before(end_ms)
    seconds = (end_ms - start_ms) / 1000
    durations = [e[2] * 1000 for e in entries if e[2] is not None]
    latency = bench.sql(f"SELECT changed_ms - answered_ms FROM bench_latency WHERE changed_ms >= "
                        f"{start_ms} AND changed_ms < {end_ms}", "imedge")
    e2e = [float(row[0]) for row in latency]
    used = Usage.between(first, last)
    memory_kib = sum(pss_kib(pid) for pid in bench.node_pids())
    step = {
        "targets": targets,
        "seconds": seconds,
        "executions": len(entries),
        "executions_per_s": len(entries) / seconds,
        "expected_executions_per_s": analysis.expected_executions_per_s(targets, intervals),
        "failures": failures,
        "measurements_per_s": (rrd_after - rrd_before) / seconds,
        "latency_p50_ms": analysis.percentile(durations, 0.50),
        "latency_p99_ms": analysis.percentile(durations, 0.99),
        "e2e_samples": len(e2e),
        "e2e_p50_ms": analysis.percentile(e2e, 0.50),
        "e2e_p99_ms": analysis.percentile(e2e, 0.99),
        "node_cores": used["node"]["cores"],
        "node_memory_mib": memory_kib / 1024,
        "rrd_files": bench.rrd_files(),
        "rrd_files_created_per_s": creation_rate,
        "warmup_s": warmup_s,
        "settled": settled,
        "usage": used,
    }
    step["polling_saturated"] = analysis.is_saturated(step)
    step["measurements_saturated"] = not settled or (
        per_target is not None and analysis.measurements_saturated(step, per_target))
    step["saturated"] = step["polling_saturated"] or step["measurements_saturated"]
    limit_input = as_limit_input(used)
    limit, evidence = analysis.limiting_resource(limit_input)
    if not settled:
        # New targets wait for their RRD files; what holds the measurement path is the file
        # creation, unless a resource of the node saturated besides it.
        creating = dict(limit_input, node_udp_drops=0, udp_drops=0, paced=(
            f"RRD files were still being created after {warmup_s:.0f} s, at "
            f"{creation_rate:.0f} per second: the metric store creates them one at a time"))
        step["measurement_limit"] = analysis.limiting_resource(creating)
    step["limited_by"] = limit if step["saturated"] else "not saturated"
    step["limit_evidence"] = evidence
    node = used["node"]
    log(f"  {step['executions_per_s']:.1f}/s of {step['expected_executions_per_s']:.1f}/s "
        f"expected, {step['measurements_per_s']:.1f} RRD updates/s, p50/p99 "
        f"{step['latency_p50_ms']}/{step['latency_p99_ms']} ms, failures {failures}, node "
        f"{node['cores']:.2f} cores (busiest {node['busiest_process']} "
        f"{node['busiest_core']:.0%}), simulator busiest {used['simulator']['busiest_core']:.0%}, "
        f"other load {used['other_cores']:.2f} cores, drops {used['udp_drops_by_group']}, RRD files {step['rrd_files']} "
        f"({creation_rate:.0f}/s, settled {settled} after {warmup_s:.0f} s); saturated: polling {step['polling_saturated']}, "
        f"measurements {step['measurements_saturated']} ({limit}: {evidence})")
    return step


def measure_discovery(bench, usage):
    log("discovery of a /16")
    responders = [f"127.200.0.{i}:161" for i in range(1, DISCOVERY_RESPONDERS + 1)]
    note = None
    try:
        bench.start_simulator("discovery", responders, sudo=True)
    except (RuntimeError, OSError) as error:
        note = f"no responders on port 161 ({error}); the discovery ran against silence"
    first = usage.snapshot()
    job = bench.rpc("snmp.scanRanges", [bench.credentials["public"], DISCOVERY_GENERATOR,
                                        {"seed": DISCOVERY_RANGE}])
    status = {}

    def finished():
        status.update(bench.rpc("snmp.getDiscoveryJobs").get(str(job), {}))
        return status.get("status") in ("finished", "failed", "aborted")

    wait_for(finished, 600, "the discovery job")
    time.sleep(2)
    last = usage.snapshot()
    status.update(bench.rpc("snmp.getDiscoveryJobs").get(str(job), {}))
    used = Usage.between(first, last)
    sent, duration_ms = status.get("sentPackets", 0), status.get("durationSendMs", 0)
    rate = sent / (duration_ms / 1000) if duration_ms else None
    limit_input = as_limit_input(used)
    # ScanJob sends bursts of 250 packets and sleeps 50 ms after each: at most 5,000/s, less the
    # time the bursts take to send. With no resource at its threshold, that pacing held the rate.
    limit_input["paced"] = "the scan job sleeps 50 ms after each burst of 250 packets"
    limit, evidence = analysis.limiting_resource(limit_input)
    return {"job": status, "addresses_per_s": rate, "responders": DISCOVERY_RESPONDERS,
            "limited_by": limit, "evidence": evidence, "note": note, "usage": used}


def measure_ingest(bench, usage):
    """Pushes a backlog of changes into the node's change stream, the ingest of the central
    database, and measures how fast the inventory feature applies them: target health rows of
    1,000 synthetic targets, created in the first round and updated in each further one."""
    total = bench.args.changes
    log(f"ingest: a backlog of {total} changes")
    stream = f"db-stream-{bench.node_uuid}"
    redis = bench.redis()
    position = lambda: bench.sql(  # noqa: E731
        f"SELECT db_stream_position FROM datanode WHERE uuid = UNHEX('"
        f"{bench.node_uuid.replace('-', '')}')", "imedge")[0][0]
    rows_before = bench.db_status(["Handler_update"])["Handler_update"]
    ids, batch = [], []
    state = ("reachable", "failing")
    target_ids = [str(uuid.uuid5(NAMESPACE, f"ingest-{i}")) for i in range(1000)]
    for index in range(total):
        target = target_ids[index % len(target_ids)]
        rounds = index // len(target_ids)
        value = json.dumps({"uuid": target, "state": state[rounds % 2]})
        action = "create" if rounds == 0 else "update"
        batch.append(("XADD", stream, "*", "action", action, "table", "snmp_target_health",
                      "key", target, "keyProperties", '["uuid"]', "value", value))
        if len(batch) == 1000 or index == total - 1:
            ids.extend(pipeline(redis, batch))
            batch = []
    redis.close()
    # The streamer applies changes while the backlog is pushed; the rate counts only what it
    # applied after the push ended, with the rest of the backlog still waiting.
    keys = [stream_id(i.decode()) for i in ids]
    first = usage.snapshot()
    pushed = time.monotonic()
    done_at_push = bisect.bisect_right(keys, stream_id(position()))
    applied_at = None
    deadline = pushed + 1800
    while time.monotonic() < deadline:
        if stream_id(position()) >= keys[-1]:
            applied_at = time.monotonic()
            break
        time.sleep(0.05)
    last = usage.snapshot()
    rows = bench.db_status(["Handler_update"])["Handler_update"] - rows_before
    used = Usage.between(first, last)
    if applied_at is None:
        return {"changes_per_s": None, "limited_by": "not saturated",
                "evidence": "the backlog was not applied within 30 minutes", "usage": used}
    seconds = applied_at - pushed
    drained = total - done_at_push
    limit_input = as_limit_input(used, "node")
    database = used["database"]
    if database["busiest_core"] > limit_input["node_busiest_core"]:
        limit_input["node_busiest_core"] = database["busiest_core"]
        limit_input["node_busiest_process"] = database["busiest_process"]
    limit, evidence = analysis.limiting_resource(limit_input)
    if limit == "not saturated":
        # A backlog keeps the path busy from start to end: whatever held it is the path itself.
        evidence = ("no resource reached its threshold; the inventory streamer applies one "
                    "statement per change in a single process")
    return {"changes": total, "drained": drained, "seconds": seconds,
            "changes_per_s": drained / seconds if drained >= total // 2 else None,
            "rows_updated": rows, "limited_by": limit, "evidence": evidence, "usage": used}


def stream_id(text):
    ms, _, seq = text.partition("-")
    return int(ms), int(seq or 0)


def pipeline(redis, commands):
    payload = []
    for args in commands:
        payload.append(b"*%d\r\n" % len(args))
        for arg in args:
            data = arg.encode() if isinstance(arg, str) else arg
            payload.append(b"$%d\r\n%s\r\n" % (len(data), data))
    redis._sock.sendall(b"".join(payload))  # noqa: SLF001
    return [redis._reply() for _ in commands]  # noqa: SLF001


# --- the report -------------------------------------------------------------------------------

def hardware(workdir):
    info = {"kernel": platform.release()}
    with open("/proc/cpuinfo", encoding="ascii", errors="replace") as handle:
        for line in handle:
            if line.startswith("model name"):
                info["cpu"] = line.split(":", 1)[1].strip()
                break
    info["cores"] = os.cpu_count()
    with open("/proc/meminfo", encoding="ascii") as handle:
        info["memory_gib"] = round(int(handle.readline().split()[1]) / 1024 / 1024, 1)
    df = subprocess.run(["df", "-hT", workdir], capture_output=True, text=True).stdout.splitlines()
    if len(df) > 1:
        fields = df[1].split()
        info["disk"] = f"{fields[1]} filesystem {fields[0]} ({fields[2]})"
    info["container"] = os.path.exists("/run/.containerenv") or os.path.exists("/.dockerenv")
    return info


def versions():
    def first_line(cmd):
        try:
            return subprocess.run(cmd, capture_output=True, text=True).stdout.splitlines()[0]
        except (OSError, IndexError):
            return None
    return {"php": first_line(["php", "-v"]),
            "redis": first_line(["/usr/bin/redis-server.distrib", "--version"])
            or first_line(["redis-server", "--version"]),
            "mariadb": first_line(["mariadbd", "--version"]),
            "rrdcached": first_line(["rrdtool"]),
            "snmpsim": first_line(["snmpsim-command-responder", "--version"])}


def scenario_oids(chosen):
    return {s["name"]: [p["oid"] for p in s["properties"] if p.get("oid")] for s in chosen}


def walk_oids(path):
    with open(path, encoding="ascii") as handle:
        return [line.split("|", 1)[0] for line in handle if "|" in line]


def build_figures(steps, discovery, ingest, reference_targets=1000):
    figures = {}
    # A step stores what the node measures once every target has its RRD files: as many per
    # target as the first step, which starts from none, ended with.
    files_per_target = steps[0]["rrd_files"] / steps[0]["targets"] if steps[0].get(
        "settled", True) else None

    def complete(step):
        if files_per_target is None or "rrd_files" not in step:
            return step.get("settled", True)
        return step["rrd_files"] >= 0.95 * files_per_target * step["targets"]
    polling = next((s for s in steps if s["polling_saturated"]), None)
    measuring = next((s for s in steps if s["measurements_saturated"]), None)
    first_saturated = next((s for s in steps if s["saturated"]), None)

    def throughput(key, field, limit_step, what, candidates=None):
        peak = max(candidates or steps, key=lambda s: s[field])
        evidence = f"{what}, peak at {peak['targets']} targets"
        if limit_step:
            limit = limit_step["limited_by"]
            evidence += (f"; saturated at {limit_step['targets']} targets, limited by {limit}: "
                         f"{limit_step['limit_evidence']}")
        else:
            limit = "not saturated"
            evidence += f"; the ramp ended at {steps[-1]['targets']} targets without saturating"
        figures[key] = {"value": peak[field], "limited_by": limit, "evidence": evidence,
                        "targets": peak["targets"]}

    # Only a settled step stores what the node measures; on the others new targets still
    # wait for their RRD files, and the rate depends on how far the creation got.
    throughput("stored_measurements_per_s", "measurements_per_s", measuring,
               "RRD updates rrdcached received with every RRD file created",
               [s for s in steps if complete(s) and not s["polling_saturated"]])
    if measuring and measuring.get("measurement_limit"):
        limit, why = measuring["measurement_limit"]
        entry = figures["stored_measurements_per_s"]
        entry["limited_by"] = limit
        entry["evidence"] = entry["evidence"].split("; saturated at")[0] + (
            f"; saturated at {measuring['targets']} targets, limited by {limit}: {why}")
    throughput("polled_targets_per_s", "executions_per_s", polling,
               "scenario executions completed")
    # Latency, CPU, and memory at the reference load: the largest step at no more than half of
    # the first saturated one, so two runs compare at the same load.
    # The reference load is fixed, so that two runs compare at the same load wherever their
    # ramps saturate; a run that saturated below it falls back to its largest calm step.
    calm = [s for s in steps if not s["saturated"]] or steps[:1]
    fixed = [s for s in calm if s["targets"] == reference_targets]
    reference = fixed[0] if fixed else calm[-1]
    ref = f"at the reference load of {reference['targets']} targets"
    at_load = {
        "scenario_latency_p50_ms": ("latency_p50_ms", False, "the duration of each execution"),
        "scenario_latency_p99_ms": ("latency_p99_ms", False, "the duration of each execution"),
        "end_to_end_latency_p50_ms": ("e2e_p50_ms", False, "from the probe's answer to its row"),
        "end_to_end_latency_p99_ms": ("e2e_p99_ms", False, "from the probe's answer to its row"),
        "cpu_cores_per_1000_targets": ("node_cores", True, "all processes of the node, its "
                                       "Redis instances and rrdcached"),
        "memory_mib_per_1000_targets": ("node_memory_mib", True, "the proportional set size of "
                                        "the same processes"),
    }
    for key, (field, per_thousand, what) in at_load.items():
        def scaled(step):
            value = step[field]
            if value is None or not per_thousand:
                return value
            return value * 1000 / step["targets"]
        entry = {"value": scaled(reference), "targets": reference["targets"],
                 "evidence": f"{ref}: {what}"}
        if first_saturated:
            at_saturation = scaled(first_saturated)
            shown = "n/a" if at_saturation is None else f"{at_saturation:.3f}"
            entry.update(limited_by=first_saturated["limited_by"], at_saturation={
                "value": at_saturation, "targets": first_saturated["targets"]})
            entry["evidence"] += (f"; {shown} at the first saturated step of "
                                  f"{first_saturated['targets']} targets, limited by "
                                  f"{first_saturated['limited_by']}: "
                                  f"{first_saturated['limit_evidence']}")
        else:
            entry["limited_by"] = "not saturated"
            entry["evidence"] += (f"; the ramp ended at {steps[-1]['targets']} targets without "
                                  "saturating")
        figures[key] = entry
    figures["discovered_addresses_per_s"] = {
        "value": discovery["addresses_per_s"], "limited_by": discovery["limited_by"],
        "evidence": (f"{discovery['job'].get('sentPackets')} addresses of {DISCOVERY_RANGE} in "
                     f"{discovery['job'].get('durationSendMs')} ms, {discovery['responders']} "
                     f"of them answering; {discovery['evidence']}")}
    figures["central_db_changes_per_s"] = {
        "value": ingest.get("changes_per_s"), "limited_by": ingest["limited_by"],
        "evidence": (f"{ingest.get('drained')} of a backlog of {ingest.get('changes')} changes "
                     f"in the ingest stream applied in {ingest.get('seconds', 0):.1f} s after "
                     f"the push; {ingest['evidence']}")}
    return figures


def run(args):
    started = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")
    # A run that died leaves its services behind; they would answer on this run's sockets.
    reap(os.path.abspath(args.workdir))
    if os.path.exists(args.workdir):
        shutil.rmtree(args.workdir)
    os.makedirs(args.workdir)
    steps_wanted = [int(s) for s in args.steps.split(",")]
    php = fetch_php_node()
    chosen = scenario_intervals()
    intervals = [s["interval"] for s in chosen]
    bench = Bench(args)
    stream = None
    try:
        bench.start_mariadb()
        log("starting the simulators")
        bench.start_simulators([f"127.0.0.1:{SIM_BASE_PORT + i}" for i in range(max(steps_wanted))])
        log("starting the PHP node")
        bench.configure_node()
        usage = Usage({"node": bench.node_pids,
                       "simulator": lambda: [p.pid for p in bench.simulators],
                       "database": lambda: [int(open(os.path.join(bench.work, "mariadb", f),
                                                     encoding="ascii").read())
                                            for f in os.listdir(os.path.join(bench.work,
                                                                             "mariadb"))
                                            if f.endswith(".pid")]})
        # Discovery and ingest run first, on the idle node: a ramp past saturation may leave
        # the PHP node unresponsive.
        discovery = measure_discovery(bench, usage)
        ingest = measure_ingest(bench, usage)
        stream = ResultStream(bench)
        stream.start()
        steps, per_target = [], None
        for targets in steps_wanted:
            step = measure_step(bench, stream, usage, targets, intervals, per_target)
            if step is None:
                break
            steps.append(step)
            if per_target is None and step["settled"]:
                per_target = step["measurements_per_s"] / targets
            if step["polling_saturated"]:
                break
    finally:
        if stream:
            stream.stopping = True
        bench.processes.stop_all()
        reap(bench.work)
    origins = analysis.scenario_origins(
        scenario_oids(chosen), walk_oids(args.walk) if args.walk else None,
        os.path.basename(args.walk) if args.walk else None)
    report = {
        "started": started,
        "hardware": hardware(args.workdir),
        "software": {"versions": versions(), "php_node": php},
        "settings": {"steps": steps_wanted, "reference": args.reference, "warmup_s": args.warmup,
                     "max_warmup_s": args.max_warmup, "window_s": args.window,
                     "simulators": args.simulators, "changes": args.changes,
                     "walk": args.walk},
        "scenario_origins": origins,
        "steps": steps,
        "discovery": discovery,
        "ingest": ingest,
        "figures": build_figures(steps, discovery, ingest, args.reference),
        "notes": [
            "Polled targets per second counts scenario executions: each polls one target once.",
            "Stored measurements per second counts the RRD updates rrdcached received; the "
            "measurement path saturates when they fall below 90 percent of the updates per "
            "target of the first step.",
            "Scenario latency is the duration the PHP node records per execution in snmp:result.",
            "End-to-end latency runs from the simulator's answer to the trigger on the changed "
            "row, before the transaction of its batch commits.",
            "CPU and memory come from a window of minutes, not from the 24 hours of the "
            "reference; memory is the proportional set size.",
        ],
    }
    other = max([s["usage"]["other_cores"] for s in steps]
                + [discovery["usage"]["other_cores"], ingest["usage"]["other_cores"]])
    report["other_load_max_cores"] = other
    if other > QUIET_CORES:
        report["notes"].append(
            f"The machine was not quiet: processes outside the benchmark used up to {other:.1f} "
            "cores during a measured window; figures of such a run do not compare.")
    missing = analysis.missing_figures(report)
    if missing:
        report["notes"].append(f"figures without a value: {', '.join(missing)}")
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=2)
    markdown = os.path.splitext(args.out)[0] + ".md"
    with open(markdown, "w", encoding="utf-8") as handle:
        handle.write(analysis.render_markdown(report))
    log(f"report: {args.out} and {markdown}")
    print(analysis.render_markdown(report))
    if args.compare:
        return compare_reports(args.compare, args.out, args.tolerance)
    return 1 if missing else 0


def compare_reports(first_path, second_path, tolerance):
    with open(first_path, encoding="utf-8") as handle:
        first = json.load(handle)
    with open(second_path, encoding="utf-8") as handle:
        second = json.load(handle)
    rows = analysis.compare(first, second, tolerance)
    for path, report in ((first_path, first), (second_path, second)):
        other = report.get("other_load_max_cores")
        if other is not None and other > QUIET_CORES:
            print(f"{os.path.basename(path)}: the machine was not quiet ({other:.1f} cores of "
                  "other load); its figures do not compare")
    worst = True
    print(f"| Figure | {os.path.basename(first_path)} | {os.path.basename(second_path)} | "
          "Deviation | Within |")
    print("| --- | ---: | ---: | ---: | --- |")
    for key, a, b, deviation, within in rows:
        shown = "n/a" if deviation is None else f"{deviation:.1%}"
        print(f"| {key} | {a} | {b} | {shown} | {'yes' if within else 'NO'} |")
        worst = worst and within
    print(f"every figure within {tolerance:.0%}: {'yes' if worst else 'no'}")
    return 0 if worst else 1


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    run_parser = sub.add_parser("run", help="measure the baseline")
    run_parser.add_argument("--workdir", default="/var/tmp/imedge-bench",
                            help="a short path: rrdcached needs its socket path under 108 bytes")
    run_parser.add_argument("--steps", default="250,500,1000,2000,4000,8000",
                            help="the numbers of targets of the ramp, comma-separated")
    run_parser.add_argument("--warmup", type=float, default=30, help="seconds before a window")
    run_parser.add_argument("--reference", type=int, default=1000,
                            help="the step whose latency, CPU, and memory the report gives")
    run_parser.add_argument("--max-warmup", type=float, default=180,
                            help="seconds a step may wait for its RRD files to be created")
    run_parser.add_argument("--window", type=float, default=60, help="seconds measured per step")
    run_parser.add_argument("--simulators", type=int, default=8,
                            help="snmpsim processes the targets are spread over")
    run_parser.add_argument("--changes", type=int, default=200000,
                            help="changes of the backlog through the ingest")
    run_parser.add_argument("--walk", help="a recorded walk (snmprec) instead of sample data")
    run_parser.add_argument("--out", default=os.path.join(REPO, ".scratch", "bench",
                                                          "baseline.json"))
    run_parser.add_argument("--compare", help="an earlier report to compare the figures with")
    run_parser.add_argument("--tolerance", type=float, default=0.10)
    rebuild_parser = sub.add_parser("rebuild", help="derive the figures of a report again")
    rebuild_parser.add_argument("report")
    compare_parser = sub.add_parser("compare", help="compare the figures of two reports")
    compare_parser.add_argument("first")
    compare_parser.add_argument("second")
    compare_parser.add_argument("--tolerance", type=float, default=0.10)
    args = parser.parse_args(argv)
    if args.command == "run":
        os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
        return run(args)
    if args.command == "rebuild":
        return rebuild(args.report)
    return compare_reports(args.first, args.second, args.tolerance)


def rebuild(path):
    """Derives the figures of a saved report again from its steps, discovery, and ingest."""
    with open(path, encoding="utf-8") as handle:
        report = json.load(handle)
    report["figures"] = build_figures(report["steps"], report["discovery"], report["ingest"],
                                      report["settings"].get("reference", 1000))
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=2)
    with open(os.path.splitext(path)[0] + ".md", "w", encoding="utf-8") as handle:
        handle.write(analysis.render_markdown(report))
    return 1 if analysis.missing_figures(report) else 0


if __name__ == "__main__":
    sys.exit(main())
