"""Measures the baseline of the PHP node: every figure of Q-1 on this machine.

    python3 bench/baseline.py run [options]      two runs back to back, each with a JSON and a
                                                 Markdown report, and their comparison
    python3 bench/baseline.py compare A B        the deviation of each figure of B from A
    python3 bench/baseline.py compare-build A B  build B against build A, judged where worse,
                                                 for reports of any one node

`scripts/bench-baseline.sh` is the one command an operator runs. A run, all inside the Dev
Container as processes (OPS-devcontainer-carries-arm64-musl-headers §4, §6):

1. fetches the PHP node at the commits of `bench/php-node.json` into a gitignored cache;
2. starts MariaDB with the central schema, snmpsim with the device data, and the PHP node with
   its snmp, metrics, and inventory features, the node's Redis instances and rrdcached;
3. raises the number of targets step by step until the node saturates, and measures at each
   step the scenario executions, their duration, the RRD updates rrdcached received, the rows
   the probe targets changed in the central database, and the resources every process used.
   The fixed steps wait until the node has created every RRD file of their targets; above the
   last of them the ramp grows by a small factor, so that the highest sustained load does not
   depend on how far past it the step that collapses lies;
4. runs a discovery of a /16 and a backlog of changes through the ingest of the central database;
5. derives each figure of Q-1 with the resource that limited it (`bench/analysis.py`).
"""

# Mirrors im-edge/node@65f829b: the home directory layout, IMEDGE_SOCKET, the worker binary path,
#   and the node.* methods
# Mirrors im-edge/snmp-feature@e264775: the snmp.* methods, the credential and target formats, the
#   metricStore setting, the scheduled scenarios and their intervals, and the discovery seed format
#   and pacing
# Mirrors im-edge/metrics-feature@46e7280: metrics.createStore, the store named snmp, and the
#   rrdcached socket of a store
# Mirrors im-edge/inventory-feature@5701d2b: the dsn settings, the central schema and its migration
#   record, and the entries of the db-stream ingest

import argparse
import bisect
import datetime
import fcntl
import getpass
import json
import os
import platform
import re
import shutil
import signal
import socket
import struct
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
# Cores that processes outside the benchmark's process tree may use before a run counts as
# disturbed.
QUIET_CORES = 0.5
# A kernel thread, from the flags of /proc/<pid>/stat (PF_KTHREAD).
PF_KTHREAD = 0x00200000
# The file the harness writes into a working directory it created; it removes no directory
# without it.
MARKER = ".imedge-bench-workdir"
# Estimates for the free-space preflight before a run has measured them (run5 of 2026-11-20):
# RRD files per target of the sample data and the size of one file, from its RRA set of
# one-second steps. A run checks again with what its warm-up measured.
FILES_PER_TARGET_ESTIMATE = 28
FILE_MIB_ESTIMATE = 2.7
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


def names_path(cmdline, path):
    """Whether a command line (arguments joined by NUL bytes) names `path` or a path below it,
    at a path boundary: /var/tmp/bench does not match /var/tmp/bench-old or /x/var/tmp/bench."""
    pattern = (rb"(?:^|[\x00\s'\"=:]|//)" + re.escape(path.rstrip("/").encode())
               + rb"(?=$|[/\x00\s'\"])")
    return re.search(pattern, cmdline) is not None


def naming(path, since=None):
    """The processes of this user, other than the harness and its ancestors, whose command line
    names `path`; with `since` (clock ticks since boot) only those started after it."""
    mine = os.getuid()
    spared = ancestors()
    found = []
    for name in os.listdir("/proc"):
        if not name.isdigit() or int(name) in spared:
            continue
        try:
            if os.stat(f"/proc/{name}").st_uid != mine:
                continue
            if since is not None:
                with open(f"/proc/{name}/stat", encoding="ascii", errors="replace") as handle:
                    if int(handle.read().rsplit(")", 1)[1].split()[19]) < since:
                        continue
            with open(f"/proc/{name}/cmdline", "rb") as handle:
                if names_path(handle.read(), path):
                    found.append(int(name))
        except (OSError, IndexError, ValueError):
            continue
    return found


def reap(path, grace=60):
    """Stops what outlived its session, such as a Redis or an rrdcached the PHP node started in
    a session of its own: every process of this user started after the harness whose command
    line names `path`. A shell, tail, or du of the user that names the directory and ran before
    the harness is left alone, as are the harness and its ancestors. Each process gets SIGTERM
    and up to `grace` seconds to exit, so that a Redis can save its data and rrdcached can flush
    its files, then SIGKILL."""
    found = []
    for pid in naming(path, since=own_start_ticks()):
        try:
            os.kill(pid, signal.SIGTERM)
            found.append(pid)
        except (OSError, ProcessLookupError):
            continue
    began = time.monotonic()
    said = began
    while found and time.monotonic() < began + grace:
        found = [pid for pid in found if os.path.exists(f"/proc/{pid}")
                 and not _zombie(pid)]
        if found and time.monotonic() - said >= 60:
            said = time.monotonic()
            log(f"  still waiting for {len(found)} processes under {path} to stop after "
                f"{said - began:.0f} s of {grace:.0f} s: {', '.join(map(process_name, found))}")
        time.sleep(0.5)
    for pid in found:
        log(f"  {process_name(pid)} ({pid}) did not stop within {grace:.0f} s: SIGKILL")
        try:
            os.kill(pid, signal.SIGKILL)
        except (OSError, ProcessLookupError):
            pass


def _zombie(pid):
    try:
        with open(f"/proc/{pid}/stat", encoding="ascii", errors="replace") as handle:
            return handle.read().rsplit(")", 1)[1].split()[0] == "Z"
    except (OSError, IndexError):
        return False


def remove_tree(path):
    """Removes a directory tree and says what survived: a failed deletion is logged, never
    hidden. Returns whether the path is gone."""
    failures = []
    shutil.rmtree(path, onexc=lambda _f, p, e: failures.append((p, e)))
    for failed, error in failures[:5]:
        log(f"  could not remove {failed}: {error}")
    if os.path.exists(path):
        log(f"  {path} survives with {len(failures)} entries that could not be removed")
        return False
    return True


def own_start_ticks():
    """The start time of this process, in clock ticks since boot."""
    with open("/proc/self/stat", encoding="ascii") as handle:
        return int(handle.read().rsplit(")", 1)[1].split()[19])


def ancestors():
    """This process and its ancestors, up to the first process of the PID namespace."""
    found, pid = set(), os.getpid()
    while pid > 0 and pid not in found:
        found.add(pid)
        try:
            with open(f"/proc/{pid}/stat", encoding="ascii", errors="replace") as handle:
                pid = int(handle.read().rsplit(")", 1)[1].split()[1])
        except (OSError, IndexError, ValueError):
            break
    return found


def alive(process, what):
    if process.poll() is not None:
        raise RuntimeError(f"{what} exited with {process.returncode}; see its log")
    return True


class CredentialTimeout(RuntimeError):
    """The node did not know a credential the harness had set, within the retry bound. Not an
    RPC error: it ends the run through its aborted report instead of counting as a step the
    node refused."""


def retry_while_no_credential(call, what, timeout=30.0, pause=1.0, clock=None, sleep=None):
    """Calls `call` until the node stops answering "Got no credential": `snmp.setCredentials`
    returns before every part of the node has the credentials, so a first use right after it
    can lose that race. Each retry is logged; after `timeout` seconds CredentialTimeout ends
    the run. Any other answer passes through."""
    clock, sleep = clock or time.monotonic, sleep or time.sleep
    began = clock()
    attempt = 0
    while True:
        try:
            return call()
        except phpnode.RpcError as error:
            if "Got no credential" not in str(error):
                raise
            attempt += 1
            waited = clock() - began
            if waited >= timeout:
                raise CredentialTimeout(
                    f"{what}: the node still had no credential after {waited:.0f} s and "
                    f"{attempt} attempts: {error}") from None
            log(f"  {what}: the node has no credential yet (attempt {attempt}), retrying in "
                f"{pause:.0f} s")
            sleep(pause)


def wait_for(predicate, timeout, what):
    began = time.monotonic()
    deadline, said = began + timeout, began
    while time.monotonic() < deadline:
        if predicate():
            return
        if time.monotonic() - said >= 60:
            said = time.monotonic()
            log(f"  still waiting for {what} after {said - began:.0f} s of {timeout:.0f} s")
        time.sleep(0.2)
    raise RuntimeError(f"timed out after {timeout:.0f}s waiting for {what}")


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


def all_processes(workdir, since, seen):
    """Every process /proc shows, keyed by (pid, start time), with its own CPU ticks, the ticks
    of the children it reaped, whether it belongs to the benchmark, and whether it is a kernel
    thread (analysis.foreign_cores).

    The benchmark is the process tree of this harness; a process of this user started after the
    harness (`since`, clock ticks since boot) whose command line names the working directory,
    such as a Redis the node started in a session of its own; and any process `seen` as part of
    it before, which stays ours when its parent dies and PID 1 adopts it. `seen` grows."""
    stats, parents = {}, {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        try:
            with open(f"/proc/{name}/stat", encoding="ascii", errors="replace") as handle:
                fields = handle.read().rsplit(")", 1)[1].split()
            uid = os.stat(f"/proc/{name}").st_uid
        except (OSError, IndexError):
            continue
        pid = int(name)
        parents[pid] = int(fields[1])
        stats[pid] = (fields, uid)
    ours = set(phpnode.descendants(os.getpid(), parents))
    mine = os.getuid()
    processes = {}
    for pid, (fields, uid) in stats.items():
        key = (pid, int(fields[19]))
        if pid not in ours and key not in seen and uid == mine and key[1] >= since:
            try:
                with open(f"/proc/{pid}/cmdline", "rb") as handle:
                    if names_path(handle.read(), workdir):
                        ours.add(pid)
            except OSError:
                pass
        if pid in ours:
            seen.add(key)
        processes[key] = {
            "ticks": int(fields[11]) + int(fields[12]),
            "children": int(fields[13]) + int(fields[14]),
            "ours": key in seen,
            "kernel": bool(int(fields[6]) & PF_KTHREAD),
        }
    return processes


class Usage:
    """Resource usage of process groups over a window, from two snapshots."""

    def __init__(self, groups, workdir):
        self.groups = groups  # name -> function returning pids
        self.workdir = workdir
        self.since = own_start_ticks()
        self.seen = set()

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
                "io": io_stall_us(), "udp": udp_drops(), "socket_drops": socket_drops,
                "processes": all_processes(self.workdir, self.since, self.seen)}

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
        result["other_cores"] = analysis.foreign_cores(first["processes"], last["processes"],
                                                       seconds, TICK)
        # What the machine did beyond the processes /proc shows: chiefly the kernel's share,
        # such as the loopback traffic of the simulator. Recorded, never a reason to discard.
        ours = sum(result[name]["cores"] for name in last["groups"])
        result["unattributed_cores"] = max(
            0.0, result["machine_busy"] * (os.cpu_count() or 1) - ours - result["other_cores"])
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
    def __init__(self, args, workdir):
        self.args = args
        self.work = workdir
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
                        "--auth-root-authentication-method=socket",
                        f"--auth-root-socket-user={getpass.getuser()}"], check=True,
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
        self.set_credentials()

    def set_credentials(self):
        self.rpc_when_ready("snmp.setCredentials", [[
            {"credential_uuid": self.credentials[name], "credential_name": name,
             "snmp_version": "2c", "security_name": name, "security_level": "noAuthNoPriv"}
            for name in ("public", "probe")]])

    def restart_node(self):
        """Restarts the PHP node after a step it did not sustain, which may leave it unresponsive.
        The metric store keeps its RRD files and, in its Redis, which file belongs to which
        measured instance, so the restarted node creates no file again."""
        mapped, files = self.mapped_instances(), self.rrd_files()
        # rrdcached writes every dirty file on SIGTERM and replays its journal on start, and
        # Redis saves and loads its data: the waits grow with the files, 10 ms per file.
        grace = max(120, files * 0.01)
        log(f"  restarting the PHP node ({files} RRD files, {mapped} mapped instances, waits up "
            f"to {grace:.0f} s)")
        self.stop_node()
        for path in (self.home, os.path.join(self.work, "metrics")):
            reap(path, grace=grace)
        self.start_node()
        wait_for(lambda: os.path.exists(self.rrdcached), grace, "rrdcached of the metric store")
        wait_for(self.store_answers, grace, "the Redis of the metric store")
        self.set_credentials()
        after_mapped, after_files = self.mapped_instances(), self.rrd_files()
        if after_mapped < mapped or after_files < files:
            raise RuntimeError(
                f"the restart lost state of the metric store: {mapped} mapped instances and "
                f"{files} RRD files before, {after_mapped} and {after_files} after; later steps "
                "would measure the creation of files again")

    def store_redis(self):
        return phpnode.Redis(os.path.join(self.work, "metrics", "redis", "redis.sock"))

    def mapped_instances(self):
        """The measured instances the metric store's Redis maps to an RRD file (HLEN ci)."""
        redis = self.store_redis()
        try:
            return int(redis.command("HLEN", "ci"))
        finally:
            redis.close()

    def store_answers(self):
        try:
            redis = self.store_redis()
            try:
                redis.command("HLEN", "ci")
            finally:
                redis.close()
            return True
        except (OSError, phpnode.RpcError):
            return False

    def files_per_target(self):
        """The RRD files of each target: the metric store's Redis maps each measured instance,
        whose first element is the target's identifier, to its file."""
        redis = self.store_redis()
        try:
            keys = redis.command("HKEYS", "ci") or []
        finally:
            redis.close()
        counts = {}
        for key in keys:
            try:
                owner = json.loads(key)[0]
            except (ValueError, IndexError, TypeError):
                continue
            counts[owner] = counts.get(owner, 0) + 1
        return counts

    def stream_lag_s(self):
        """How far the metric store's update handler lags behind its stream, in seconds of
        stream time: 0 when it has sent everything to rrdcached."""
        redis = self.store_redis()
        try:
            last = redis.command("GET", "metrics:stream-last-pos")
            try:
                info = redis.command("XINFO", "STREAM", "metrics:stream")
            except phpnode.RpcError:
                return 0.0
        finally:
            redis.close()
        fields = dict(zip(info[0::2], info[1::2]))
        newest = fields.get(b"last-generated-id", b"0-0").decode()
        done = (last or b"0-0").decode()
        return max(0.0, (stream_id(newest)[0] - stream_id(done)[0]) / 1000)

    def node_pids(self):
        return phpnode.process_tree(self.node.pid) if self.node else []

    def redis(self):
        return phpnode.Redis(os.path.join(self.home, "redis", "redis.sock"))

    def rrd_updates(self):
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        # After a restart at saturation, rrdcached replays its journal before it answers.
        sock.settimeout(120)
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

    def set_targets(self, indices):
        """Known targets with these indices; every twentieth index is a probe, and at least
        five of a small set."""
        indices = list(indices)
        every = max(1, min(20, len(indices) // 5))
        targets = {}
        for index in indices:
            identifier = str(uuid.uuid5(NAMESPACE, f"target-{index}"))
            credential = self.credentials["probe" if index % every == 0 else "public"]
            targets[identifier] = {"identifier": identifier,
                                   "address": f"127.0.0.1:{SIM_BASE_PORT + index}",
                                   "credentialUuid": credential}
        retry_while_no_credential(lambda: self.rpc("snmp.setKnownTargets", [targets]),
                                  "snmp.setKnownTargets")
        return list(targets)

    @staticmethod
    def target_id(index):
        """How the metric store names the target of an index: its UUID for the PHP node."""
        return str(uuid.uuid5(NAMESPACE, f"target-{index}"))

    def dropped(self):
        """Measurements the node dropped on overload; the PHP node queues in Redis instead."""
        return 0

    def failures_in_log(self, offset):
        path = os.path.join(self.work, "node.log")
        with open(path, "rb") as handle:
            handle.seek(offset)
            data = handle.read()
        return len(re.findall(rb"Polling \S+ on \S+ failed", data)), offset + len(data)

    def log_size(self):
        return os.path.getsize(os.path.join(self.work, "node.log"))


RUST_NODE = "4f1c7a2e-0b5d-4e8a-9c3f-2d6b8e1a7f42"
RUST_STORE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e0c"
STATS = re.compile(r"imedge: stats (.*)$")


class RustBench(Bench):
    """The Rust node under the same load and figures (ticket 13-metric-store): it polls the
    simulator's targets through the section [bench] of its configuration, which a build with
    the Cargo feature bench takes, and stores into its metric store `snmp` in the same layout,
    `<workdir>/metrics/rrdcached`. A new set of targets restarts it, as the file holds them. It
    reports its polls, drops, and writes in a stats line of its log every 10 s, which stands in
    for the PHP node's Redis; it has no central database, so no end-to-end latency."""

    def __init__(self, args, workdir):
        super().__init__(args, workdir)
        self.binary = os.path.abspath(args.rust_binary)
        self.store = os.path.join(self.work, "metrics")
        self.rrdcached = os.path.join(self.store, "rrdcached", "rrdcached.sock")
        self.control = os.path.join(self.work, "node.sock")
        self.targets = []

    @staticmethod
    def target_id(index):
        return f"127.0.0.1:{SIM_BASE_PORT + index}"

    def write_config(self):
        targets = ", ".join(f'"{t}"' for t in self.targets)
        with open(os.path.join(self.work, "node.toml"), "w", encoding="utf-8") as handle:
            handle.write(f"""[node]
uuid = "{RUST_NODE}"
name = "bench-rust"
role = "edge"
socket = "{os.path.join(self.work, 'node.sock')}"
state = "{os.path.join(self.work, 'state.redb')}"

[metric-stores."{self.store}"]
name = "snmp"
uuid = "{RUST_STORE}"

[bench]
community = "public"
targets = [{targets}]
""")

    def start_node(self):
        self.write_config()
        self.node = self.processes.start(
            [self.binary, "run", "--config", os.path.join(self.work, "node.toml")],
            os.path.join(self.work, "node.log"), cwd=self.work)
        wait_for(lambda: alive(self.node, "the Rust node") and os.path.exists(self.control),
                 600, "the Rust node")

    def configure_node(self):
        self.start_node()

    def set_targets(self, indices):
        targets = [self.target_id(i) for i in indices]
        if targets != self.targets:
            self.targets = targets
            self.stop_node()
            self.start_node()
        return targets

    def restart_node(self):
        files = self.rrd_files()
        log(f"  restarting the Rust node ({files} RRD files)")
        self.stop_node()
        self.start_node()
        if self.mapped_instances() < files:
            raise RuntimeError("the restart lost the inventory of the metric store")

    def inventory(self):
        path = os.path.join(self.store, "imedge-rrd-inventory.jsonl")
        entries = {}
        try:
            with open(path, encoding="utf-8") as handle:
                for line in handle:
                    entry = json.loads(line)
                    if "deleted" in entry:
                        entries = {k: v for k, v in entries.items() if v != entry["deleted"]}
                    else:
                        key = (entry["device"], entry["metric"], entry["instance"])
                        entries[key] = entry["filename"]
        except FileNotFoundError:
            pass
        return entries

    def mapped_instances(self):
        return len(self.inventory())

    def files_per_target(self):
        counts = {}
        for device, _metric, _instance in self.inventory():
            counts[device] = counts.get(device, 0) + 1
        return counts

    def stats(self):
        """The counters of the last stats line of the node's log, with the time it was read."""
        last = {}
        try:
            with open(os.path.join(self.work, "node.log"), "rb") as handle:
                handle.seek(max(0, os.path.getsize(handle.name) - 65536))
                for line in handle.read().decode(errors="replace").splitlines():
                    match = STATS.search(line)
                    if match:
                        last = dict(pair.split("=", 1) for pair in match.group(1).split())
        except FileNotFoundError:
            pass
        return {k: int(v) for k, v in last.items()}

    def dropped(self):
        return self.stats().get("dropped", 0)

    def stream_lag_s(self):
        """A stand-in for the PHP store's lag: a queue to the metric store of 5,000 measurements
        or more, a batch the writer has not taken, counts as a lag that does not drain."""
        queued = self.stats().get("queued", 0)
        return 0.0 if queued < 5000 else float("inf")

    def failures_in_log(self, offset):
        failures = self.stats().get("poll_failures", 0)
        return max(0, failures - offset), failures

    def log_size(self):
        return 0

    def sql(self, statement, database=None, check=True):
        return []


class RustStream:
    """The scenario executions of the Rust node from its stats lines: the polls it counted,
    sampled every second with the time of each sample, and read between two samples by linear
    interpolation. No duration per execution."""

    def __init__(self, bench):
        self.bench = bench
        self.samples = []
        self.stopping = False
        self.thread = threading.Thread(target=self.run, daemon=True)

    def start(self):
        self.thread.start()

    def run(self):
        last = None
        while not self.stopping:
            polls = self.bench.stats().get("polls")
            if polls is not None and polls != last:
                self.samples.append((int(time.time() * 1000), polls))
                last = polls
            time.sleep(1)

    def window(self, start_ms, end_ms):
        def at(ms):
            before = [(t, p) for t, p in self.samples if t <= ms]
            after = [(t, p) for t, p in self.samples if t > ms]
            if not before:
                return 0
            (t0, p0) = before[-1]
            if not after or after[0][1] < p0:
                return p0
            (t1, p1) = after[0]
            return p0 + (p1 - p0) * (ms - t0) / (t1 - t0)
        # A restart starts the count again; a window never spans one.
        count = max(0, round(at(end_ms) - at(start_ms)))
        return [(start_ms, "", None)] * count

    def forget_before(self, ms):
        pass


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
        redis, last = None, b"$"
        while not self.stopping:
            # A restart of the node restarts its Redis; the stream survives, so reading goes on
            # from the last entry read.
            try:
                if redis is None:
                    redis = self.bench.redis()
                answer = redis.command("XREAD", "COUNT", 10000, "BLOCK", 500, "STREAMS",
                                       "snmp:result", last)
            except (OSError, phpnode.RpcError):
                if redis is not None:
                    redis.close()
                redis = None
                time.sleep(1)
                continue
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
        if redis is not None:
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

def warm_up(bench, have, targets, warmup):
    """Lets the node create the RRD files of targets `have`..`targets`-1 before a step measures
    them, in chunks it sustains, and keeps them: the metric store holds a file per measured
    instance once created, also after its target is gone. Every target must end with as many
    files as the first complete one, so no step is measured while files are still created.

    `warmup` collects the outcome: `files_per_target`, `created`, `seconds`, `incomplete`
    (targets that never got all files), and `file_mib` (the mean size of a file)."""
    chunk = bench.args.warmup_chunk
    for start in range(have, targets, chunk):
        indices = list(range(start, min(start + chunk, targets)))
        log(f"  warm-up: RRD files of targets {indices[0]} to {indices[-1]}")
        files_before = bench.rrd_files()
        check_disk(bench.work, len(indices) * warmup.get("files_per_target",
                                                       FILES_PER_TARGET_ESTIMATE),
                   warmup.get("file_mib", FILE_MIB_ESTIMATE))
        bench.set_targets(indices)
        identifiers = [bench.target_id(i) for i in indices]
        # The budget of --max-warmup starts once the node has the targets, after any retry.
        began = time.monotonic()
        previous, complete = None, False
        while time.monotonic() - began < bench.args.max_warmup:
            time.sleep(15)
            counts = bench.files_per_target()
            # The count of a complete target: the most any target has; the node's measurements
            # of itself count for no target. Complete once no file was added for a check and
            # every target of the chunk has that many.
            per_target = max((counts.get(t, 0) for t in identifiers),
                             default=0)
            per_target = max(per_target, warmup.get("files_per_target", 0))
            total = sum(counts.values())
            if previous == total and per_target and all(
                    counts.get(t, 0) >= per_target for t in identifiers):
                complete = True
                break
            previous = total
        seconds = time.monotonic() - began
        counts = bench.files_per_target()
        per_target = max((counts.get(t, 0) for t in identifiers), default=0)
        warmup["files_per_target"] = max(warmup.get("files_per_target", 0), per_target)
        missing = [t for t in identifiers if counts.get(t, 0) < warmup["files_per_target"]]
        warmup["incomplete"] = warmup.get("incomplete", 0) + len(missing)
        created = bench.rrd_files() - files_before
        warmup["created"] = warmup.get("created", 0) + created
        warmup["seconds"] = warmup.get("seconds", 0.0) + seconds
        warmup["file_mib"] = data_mib(bench.work) / max(1, bench.rrd_files())
        log(f"    {created} files in {seconds:.0f} s ({created / seconds:.0f}/s), "
            f"{warmup['files_per_target']} per target, {len(missing)} targets incomplete"
            f"{'' if complete else ', cut short by --max-warmup'}")
    return targets


def data_mib(work):
    total = 0
    for root, _dirs, files in os.walk(os.path.join(work, "metrics", "rrdcached", "data")):
        for name in files:
            try:
                total += os.stat(os.path.join(root, name)).st_blocks * 512
            except OSError:
                continue
    return total / 1024 / 1024


def check_disk(path, files, file_mib):
    """Refuses to go on when the file system of `path` lacks room for `files` more RRD files."""
    need = files * file_mib * 1024 * 1024 * 1.05
    free = shutil.disk_usage(path).free
    if free < need:
        raise RuntimeError(f"{path} has {free / 2**30:.0f} GiB free, {need / 2**30:.0f} GiB "
                           f"needed for {files} RRD files of {file_mib:.1f} MiB")


def measure_step(bench, stream, usage, targets, intervals, per_target, files_per_target,
                 drain=True):
    """One step of the ramp, at `targets` targets whose RRD files the warm-up created.
    `per_target` is the RRD updates per second and target of the first step, or None at it.
    With `drain` the step first waits until the metric store's backlog is sent; a step above a
    load whose storing already failed skips that wait, as its backlog would not drain."""
    log(f"step: {targets} targets")
    files_before = bench.rrd_files()
    try:
        bench.set_targets(range(targets))
    except (OSError, phpnode.RpcError) as error:
        log(f"  the node did not take {targets} targets: {error}")
        return None
    began = time.monotonic()
    time.sleep(bench.args.warmup)
    # A step after one whose measurements fell short starts once the metric store has sent its
    # backlog on to rrdcached, so that the backlog does not count for this step.
    lag = bench.stream_lag_s()
    while drain and lag > 2 and time.monotonic() - began < bench.args.warmup + 300:
        time.sleep(5)
        lag = bench.stream_lag_s()
    warmup_s = time.monotonic() - began
    # The warm-up created every file of these targets: a file created now means the node lost
    # its mapping, and the window would measure file creation.
    created_before_window = bench.rrd_files() - files_before
    if created_before_window:
        log(f"  {created_before_window} RRD files were created after the warm-up; the step does "
            "not count for storing")
    _failures, offset = bench.failures_in_log(bench.log_size())
    dropped_before = bench.dropped()
    rrd_before = bench.rrd_updates()
    first = usage.snapshot()
    start_ms = int(time.time() * 1000)
    time.sleep(bench.args.window)
    end_ms = int(time.time() * 1000)
    last = usage.snapshot()
    rrd_after = bench.rrd_updates()
    dropped = bench.dropped() - dropped_before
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
    counts = bench.files_per_target()
    complete = not created_before_window and all(
        counts.get(bench.target_id(i), 0) >= files_per_target
        for i in range(targets))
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
        "rrd_files_created": bench.rrd_files() - files_before,
        "files_complete": complete,
        "rrd_files_created_before_window": created_before_window,
        "stream_lag_s": bench.stream_lag_s(),
        "dropped": dropped,
        "warmup_s": warmup_s,
        "usage": used,
    }
    step["polling_saturated"] = analysis.is_saturated(step)
    # The measurement path saturates when it stores less per target than at the first step,
    # or when its backlog grows; a step whose files are not all there does not decide it.
    step["measurements_saturated"] = not complete or step["stream_lag_s"] > 10 or dropped > 0 or (
        per_target is not None and analysis.measurements_saturated(step, per_target))
    step["saturated"] = step["polling_saturated"] or step["measurements_saturated"]
    limit, evidence = analysis.limiting_resource(as_limit_input(used))
    if not step["saturated"]:
        step["limited_by"] = "not saturated"
    elif limit == "not saturated":
        # The step fell short, but no resource reached its threshold: the limit is unknown.
        step["limited_by"] = "undetermined"
        evidence = f"the step saturated, but no resource reached its threshold ({evidence})"
    else:
        step["limited_by"] = limit
    step["limit_evidence"] = evidence
    node = used["node"]
    log(f"  {step['executions_per_s']:.1f}/s of {step['expected_executions_per_s']:.1f}/s "
        f"expected, {step['measurements_per_s']:.1f} RRD updates/s (lag "
        f"{step['stream_lag_s']:.0f} s), p50/p99 {step['latency_p50_ms']}/"
        f"{step['latency_p99_ms']} ms, failures {failures}, node {node['cores']:.2f} cores "
        f"(busiest {node['busiest_process']} {node['busiest_core']:.0%}), simulator busiest "
        f"{used['simulator']['busiest_core']:.0%}, other load {used['other_cores']:.2f} cores "
        f"(unattributed {used['unattributed_cores']:.2f}), drops {used['udp_drops_by_group']}, "
        f"files complete {complete}, {step['rrd_files_created']} created; saturated: polling "
        f"{step['polling_saturated']}, measurements {step['measurements_saturated']} "
        f"({limit}: {evidence})")
    return step


def measure_discovery(bench, usage):
    log("discovery of a /16")
    responders = [f"127.200.0.{i}:161" for i in range(1, DISCOVERY_RESPONDERS + 1)]
    note = None
    try:
        bench.start_simulator("discovery", responders, sudo=True)
    except (RuntimeError, OSError) as error:
        note = f"no responders on port 161 ({error}); the discovery ran against silence"
    # The window starts with the attempt that the node accepts: the pauses of a retry for a
    # credential the node does not know yet stay out of the usage, which feeds the limit.
    attempts, window = [], {}

    def scan():
        attempts.append(1)
        window["first"] = usage.snapshot()
        return bench.rpc("snmp.scanRanges", [bench.credentials["public"], DISCOVERY_GENERATOR,
                                             {"seed": DISCOVERY_RANGE}])

    job = retry_while_no_credential(scan, "snmp.scanRanges")
    first, retries = window["first"], len(attempts) - 1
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
    if retries:
        evidence += (f"; snmp.scanRanges was retried {retries} times until the node knew the "
                     "credential, outside the measured window")
    return {"job": status, "addresses_per_s": rate, "responders": DISCOVERY_RESPONDERS,
            "limited_by": limit, "evidence": evidence, "note": note, "usage": used,
            "credential_retries": retries}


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


# --- the Rust hub -----------------------------------------------------------------------------

# The hub of the benchmark. The change sources of `imedge-hub-load` check its certificate by its
# UUID as a DNS name, which the hub's CA writes into every node certificate.
HUB_UUID = "3c0f6a52-81d4-4b7e-9f2a-6d5e4c3b2a19"
# The roles extension of a node certificate under the base of a build without
# IMEDGE_ROLES_OID_BASE (SEC-mtls-node-identity-roles §3, crates/imedge-adapter-pki/build.rs); a
# node of the hub link needs the role peer.
ROLES_OID = f"{os.environ.get('IMEDGE_ROLES_OID_BASE', '1.3.6.1.4.1.32473')}.509.2"
HUB_NAME = HUB_UUID
# The line in which the hub names the settings of its writing connection.
HUB_WRITER = re.compile(r"writes with journal_mode=(\S+) synchronous=(\S+)")
# The server settings that decide whether a commit of the hub in MySQL mode is durable, which the
# hub checks at its start (DAT-mysql-mode-ends-with-rest, API-hub-link-protocol §8).
MYSQL_DURABILITY = ("innodb_flush_log_at_trx_commit", "sync_binlog", "log_bin")
# The answer of `imedge-hub stream <node>`.
HUB_STREAM = re.compile(r"written up to (\d+-\d+), (flowing|stopped: .*)$")


def openssl(*args):
    result = subprocess.run(["openssl", *args], capture_output=True, text=True, check=False)
    if result.returncode != 0:
        raise RuntimeError(f"openssl {args[0]} failed: {result.stderr.strip()}")


def hub_pki(directory, nodes, state):
    """A CA of the run with openssl, and a certificate for each node UUID of `nodes`, each with its
    P-256 key: the layout `imedge-hub-load` reads, ca.pem and nodes/<uuid>.pem and .key. The hub
    requires the node UUID as the URI of a certificate (SEC-mtls-node-identity-roles §2), and the
    role peer in its roles extension for the hello of the hub link (§3). The CA goes into keys/
    of the hub's new state directory `state` as the hub's own, so that the hub issues its own
    certificate from it (SEC-hub-ca-one-online-key §7, §22)."""
    os.makedirs(os.path.join(directory, "nodes"))
    config = os.path.join(directory, "openssl.cnf")
    with open(config, "w", encoding="ascii") as handle:
        handle.write("[req]\ndistinguished_name = dn\n[dn]\n"
                     "[ca]\nbasicConstraints = critical,CA:TRUE\n"
                     "keyUsage = critical,keyCertSign\nsubjectKeyIdentifier = hash\n")
    ca, ca_key = os.path.join(directory, "ca.pem"), os.path.join(directory, "ca.key")
    curve = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-noenc"]
    openssl("req", "-x509", *curve, "-keyout", ca_key, "-out", ca, "-days", "7",
            "-subj", "/CN=imedge benchmark CA", "-config", config, "-extensions", "ca")

    def issue(stem, node, dns=None):
        names = f"URI:urn:uuid:{node}" + (f",DNS:{dns}" if dns else "")
        extensions = f"{stem}.cnf"
        with open(extensions, "w", encoding="ascii") as handle:
            handle.write("[leaf]\nbasicConstraints = critical,CA:FALSE\n"
                         "keyUsage = critical,digitalSignature\n"
                         f"extendedKeyUsage = serverAuth,clientAuth\nsubjectAltName = {names}\n"
                         f"{ROLES_OID} = ASN1:SEQUENCE:roles\n[roles]\nrole = UTF8:peer\n")
        openssl("req", "-new", *curve, "-keyout", f"{stem}.key", "-out", f"{stem}.csr",
                "-subj", f"/CN={node}", "-config", config)
        openssl("x509", "-req", "-in", f"{stem}.csr", "-CA", ca, "-CAkey", ca_key,
                "-set_serial", str(uuid.UUID(node).int >> 64), "-days", "7",
                "-extfile", extensions, "-extensions", "leaf", "-out", f"{stem}.pem")
        os.remove(f"{stem}.csr")
        os.remove(extensions)

    for node in nodes:
        issue(os.path.join(directory, "nodes", node), node)
    keys = os.path.join(state, "keys")
    os.makedirs(keys, mode=0o700)
    os.chmod(state, 0o700)
    os.chmod(keys, 0o700)
    for source, name in ((ca_key, "ca.key"), (ca, "ca.pem")):
        with open(source, "rb") as handle:
            content = handle.read()
        descriptor = os.open(os.path.join(keys, name), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(descriptor, "wb") as handle:
            handle.write(content)


def hub_durable(writer):
    """Whether the hub of these settings of its writing connection acknowledges only durable
    positions: synchronous=FULL in SQLite mode, as it ships; in MySQL mode, the server's
    settings that the hub demands at its start."""
    writer = writer or {}
    if writer.get("store") == "mysql":
        return (writer.get("innodb_flush_log_at_trx_commit") == "1"
                and (writer.get("log_bin") in ("0", "OFF") or writer.get("sync_binlog") == "1"))
    return writer.get("synchronous") == "FULL"


class HubBench:
    """The Rust hub of `--hub-binary` with its hub link on the loopback, and the change sources
    of `--load-binary`: in SQLite mode as it ships, or with `--hub-store mysql` in MySQL mode on
    a MariaDB of its own with the PHP hub's schema, the binary log on with `--hub-log-bin`."""

    def __init__(self, args, workdir):
        self.args = args
        self.work = workdir
        self.processes = Processes()
        self.hub = None
        self.sources = []
        self.config = os.path.join(workdir, "hub.toml")
        self.pki = os.path.join(workdir, "pki")
        # The node of the backlog first, then the nodes of the load, in the order of their
        # UUIDs, which is the order imedge-hub-load reads them in.
        self.nodes = sorted(str(uuid.uuid5(NAMESPACE, f"hub-node-{i}"))
                            for i in range(1 + args.hub_nodes))
        self.address = None
        self.db_socket = None
        self.mariadb = None

    def start_mariadb(self):
        """The MariaDB of the MySQL mode, with the PHP hub's schema of the PHP baseline and its
        version record, as `Bench.start_mariadb` starts the PHP hub's, and with the binary log
        under `--hub-log-bin`, synchronised at each commit as the hub demands."""
        data = os.path.join(self.work, "mariadb")
        subprocess.run(["mariadb-install-db", f"--datadir={data}", "--skip-test-db",
                        "--auth-root-authentication-method=socket",
                        f"--auth-root-socket-user={getpass.getuser()}"], check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.db_socket = os.path.join(self.work, "mysql.sock")
        binary_log = ([f"--log-bin={os.path.join(data, 'binlog')}", "--sync-binlog=1"]
                      if self.args.hub_log_bin else [])
        self.mariadb = self.processes.start(
            ["mariadbd", "--no-defaults", f"--datadir={data}", f"--socket={self.db_socket}",
             "--skip-networking", "--innodb-buffer-pool-size=1G", *binary_log],
            os.path.join(self.work, "mariadb.log"))
        wait_for(lambda: self.sql("SELECT 1", check=False) is not None, 60, "MariaDB")
        self.sql("CREATE DATABASE imedge CHARACTER SET utf8mb4")
        with open(os.path.join(CACHE, "inventory-feature", "schema", "mysql.sql"), "rb") as schema:
            subprocess.run(self.mariadb_cmd("imedge"), stdin=schema, check=True)
        self.sql("INSERT IGNORE INTO schema_migration VALUES (15, 'inventory', NOW())", "imedge")

    def mariadb_cmd(self, database=None):
        cmd = ["mariadb", "--no-defaults", "-S", self.db_socket, "-u", getpass.getuser(),
               "-N", "-B"]
        return cmd + ([database] if database else [])

    def sql(self, statement, database=None, check=True):
        result = subprocess.run(self.mariadb_cmd(database) + ["-e", statement],
                                capture_output=True, text=True, check=False)
        if result.returncode != 0:
            if check:
                raise RuntimeError(f"SQL failed: {result.stderr.strip()}")
            return None
        return [line.split("\t") for line in result.stdout.splitlines()]

    def write_config(self):
        hub_pki(self.pki, self.nodes, os.path.join(self.work, "state"))
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            self.address = f"127.0.0.1:{probe.getsockname()[1]}"
        with open(self.config, "w", encoding="utf-8") as handle:
            handle.write(
                f'[node]\nuuid = "{HUB_UUID}"\nname = "bench-hub"\nrole = "hub"\n'
                f'[hub]\nstate_directory = "{self.work}/state"\n'
                f'admin_socket = "{self.work}/admin.sock"\n'
                f'[hub-link]\nlisten = "{self.address}"\n')
            if self.db_socket:
                handle.write(f'[store]\nbackend = "mysql"\n[store.mysql]\n'
                             f'socket = "{self.db_socket}"\ndatabase = "imedge"\n'
                             f'user = "{getpass.getuser()}"\n')

    def start_hub(self):
        self.hub = self.processes.start([self.args.hub_binary, "run", "--config", self.config],
                                        os.path.join(self.work, "hub.log"))
        host, port = self.address.rsplit(":", 1)

        def listening():
            alive(self.hub, "the hub")
            try:
                socket.create_connection((host, int(port)), timeout=1).close()
                return True
            except OSError:
                return False
        wait_for(listening, 60, "the hub link of the hub")

    def writer_settings(self):
        """The journal mode and the synchronous of the hub's writing connection, as its log names
        them; in MySQL mode the server's settings that decide whether a commit is durable."""
        if self.db_socket:
            values = dict(self.sql("SHOW GLOBAL VARIABLES WHERE Variable_name IN ("
                                   + ",".join(f"'{n}'" for n in MYSQL_DURABILITY) + ")"))
            return {"store": "mysql", **{name: values.get(name) for name in MYSQL_DURABILITY}}
        with open(os.path.join(self.work, "hub.log"), encoding="utf-8", errors="replace") as log:
            match = HUB_WRITER.search(log.read())
        return ({"journal_mode": match.group(1), "synchronous": match.group(2)} if match
                else None)

    def hub_pids(self):
        return phpnode.process_tree(self.hub.pid) if self.hub else []

    def db_pids(self):
        """The MariaDB of the MySQL mode, which writes what the hub sends it."""
        return [self.mariadb.pid] if self.mariadb and self.mariadb.poll() is None else []

    def source_pids(self):
        return [p.pid for p in self.sources if p.poll() is None]

    def run_sources(self, name, args, timeout):
        """Runs imedge-hub-load with `args` against the hub, and returns its JSON report."""
        out = os.path.join(self.work, f"{name}.json")
        command = [self.args.load_binary, *args, "--hub", self.address, "--hub-name", HUB_NAME,
                   "--pki", self.pki]
        with open(out, "wb") as stdout, open(os.path.join(self.work, f"{name}.log"), "ab") as err:
            process = subprocess.Popen(command, stdout=stdout, stderr=err,
                                       stdin=subprocess.DEVNULL)
            self.sources.append(process)
            try:
                status = process.wait(timeout)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
                raise RuntimeError(f"the change sources of {name} ran past {timeout} s") from None
            finally:
                self.sources.remove(process)
        if status != 0:
            raise RuntimeError(f"the change sources of {name} failed with {status}; see "
                               f"{os.path.join(self.work, name + '.log')}")
        with open(out, encoding="utf-8") as handle:
            return json.load(handle)

    def stream(self, node):
        """What `imedge-hub stream` says of the node: the position written, and its state."""
        result = subprocess.run([self.args.hub_binary, "stream", node, "--config", self.config],
                                capture_output=True, text=True, check=False)
        match = HUB_STREAM.search(result.stdout.strip())
        return (match.group(1), match.group(2)) if match else (None, result.stderr.strip())


def hub_usage(bench):
    return Usage({"node": bench.hub_pids, "simulator": bench.source_pids,
                  "database": bench.db_pids}, bench.work)


def hub_limit(used, saturated_why):
    """The resource that limited a measurement of the hub, as measure_ingest names it."""
    limit, evidence = analysis.limiting_resource(as_limit_input(used, "node"))
    if limit == "not saturated":
        evidence = saturated_why
    return limit, evidence


def measure_hub_ingest(bench, usage):
    """The backlog of the PHP baseline through the hub link: one node holds --changes changes
    before the hub reads it, and the sources time the hub from its first read to the read that
    asks from the last change, which the hub sends only once the transaction holding it
    committed. The hub's own answer to `imedge-hub stream` confirms the position."""
    total = bench.args.changes
    log(f"hub ingest: a backlog of {total} changes")
    first = usage.snapshot()
    run = bench.run_sources("ingest", ["backlog", "--first", "0", "--changes", str(total)],
                            timeout=1900)
    last = usage.snapshot()
    used = Usage.between(first, last)
    written, state = bench.stream(run["node"])
    limit, evidence = hub_limit(used, "no resource reached its threshold; the hub's one writer "
                                      "applies the entries of a read in one transaction")
    confirmed = written == run["newest"] and state == "flowing"
    return {"changes": total, "drained": total, "seconds": run["seconds"],
            "changes_per_s": run["changes_per_s"] if confirmed else None,
            "hub_position": written, "hub_state": state, "newest": run["newest"],
            "limited_by": limit, "evidence": evidence, "usage": used}


def measure_hub_load(bench, usage):
    """Q-6: --hub-nodes change sources, each a registered node, push --hub-rate changes per
    second in total for --hub-seconds; the sources sample every second how far each node's
    stored position lags behind the newest change it pushed, and then time the drain. The hub's
    own answer to `imedge-hub stream` confirms each node's position."""
    nodes, rate, seconds = bench.args.hub_nodes, bench.args.hub_rate, bench.args.hub_seconds
    log(f"hub load: {nodes} nodes at {rate} changes/s for {seconds} s")
    first = usage.snapshot()
    run = bench.run_sources("load", ["load", "--first", "1", "--nodes", str(nodes),
                                     "--rate", str(rate), "--seconds", str(seconds),
                                     "--drained-below", str(analysis.HUB_DRAINED_S),
                                     "--drain-at-most", str(2 * analysis.HUB_DRAIN_WITHIN_S)],
                            timeout=seconds + 600)
    last = usage.snapshot()
    used = Usage.between(first, last)
    run["unconfirmed"] = []
    for entry in run["positions"]:
        written, state = bench.stream(entry["node"])
        if written != entry["newest"] or state != "flowing":
            run["unconfirmed"].append({"node": entry["node"], "newest": entry["newest"],
                                       "hub_position": written, "hub_state": state})
    run["usage"] = used
    run["limited_by"], run["evidence"] = hub_limit(used, "no resource reached its threshold")
    return run


def run_hub(args, out, workdir):
    """One run of the hub: the backlog of the PHP baseline (Q-1), then the load of Q-6."""
    started = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")
    os.makedirs(workdir)
    bench = HubBench(args, workdir)
    ingest, load, writer, aborted = None, None, None, None
    try:
        if args.hub_store == "mysql":
            log("starting MariaDB for the hub in MySQL mode")
            bench.start_mariadb()
        bench.write_config()
        log("starting the Rust hub")
        bench.start_hub()
        writer = bench.writer_settings()
        usage = hub_usage(bench)
        ingest = measure_hub_ingest(bench, usage)
        load = measure_hub_load(bench, usage)
    except (RuntimeError, OSError, KeyError, ValueError) as error:
        aborted = f"{type(error).__name__}: {error}"
        log(f"run aborted: {aborted}")
    finally:
        bench.processes.stop_all()
        reap(bench.work)
    ingest = ingest or dict(NOT_MEASURED, changes_per_s=None)
    report = {
        "started": started,
        "node": "hub",
        "hardware": hardware(workdir),
        "software": {"versions": versions(), "rust_hub": {
            "binary": os.path.abspath(args.hub_binary),
            "build": binary_build(args.hub_binary),
            "load_binary": os.path.abspath(args.load_binary),
            "commit": first_line(["git", "-C", REPO, "rev-parse", "HEAD"])}},
        "settings": {"changes": args.changes, "hub_nodes": args.hub_nodes,
                     "hub_rate": args.hub_rate, "hub_seconds": args.hub_seconds,
                     "hub_store": args.hub_store, "writer": writer},
        "ingest": ingest,
        "load": load,
        "figures": {"central_db_changes_per_s": ingest_figure(ingest, "hub")},
        "measured": ["central_db_changes_per_s"],
        "scale": analysis.hub_scale(load) if load else None,
        "steps": [],
        "notes": [
            ("The Rust hub in SQLite mode as it ships: one writing connection with the settings "
             "of `settings.writer`, " if args.hub_store == "sqlite" else
             "The Rust hub in MySQL mode on a MariaDB of the run with the PHP hub's schema, the "
             "server's settings that decide durability in `settings.writer`: ")
            + "batched transactions, and the position of each node "
            "acknowledged only after its commit. The backlog of the PHP baseline reaches it as "
            "the change stream of one node over the hub link; the figure counts from the hub's "
            "first read to its read from the last change.",
            "The scale of Q-6: each node is a change source of imedge-hub-load and a registered "
            "node of the hub; the lag is the stream time between a node's stored position and "
            "the newest change it pushed.",
            f"The hub binary measured is linked {binary_build(args.hub_binary)} "
            "(`software.rust_hub.build`). A release ships static musl builds (Q-2); a "
            "dynamic glibc binary leaves what musl costs the hub unmeasured.",
        ],
    }
    if aborted:
        report["aborted"] = aborted
        report["notes"].insert(0, f"ABORTED: {aborted}")
    loads = [part["usage"]["other_cores"] for part in (ingest, load or {})
             if part.get("usage")]
    report["other_load_max_cores"] = max(loads) if loads else None
    with open(out, "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=2)
    markdown = os.path.splitext(out)[0] + ".md"
    with open(markdown, "w", encoding="utf-8") as handle:
        handle.write(analysis.render_markdown(report))
    log(f"report: {out} and {markdown}")
    print(analysis.render_markdown(report))
    held = report["scale"] and report["scale"]["held"]
    return 1 if aborted or analysis.missing_figures(report) or not held else 0


# --- the report -------------------------------------------------------------------------------

def hardware(workdir):
    info = {"kernel": platform.release(), "boot_id": boot_id()}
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


def boot_id():
    """The kernel's identifier of the current boot; it changes with every restart of the host."""
    try:
        with open("/proc/sys/kernel/random/boot_id", encoding="ascii") as handle:
            return handle.read().strip()
    except OSError:
        return None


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


def search_results(steps):
    """(targets, polling ok, storing ok) of each step, for analysis.next_step and .bracket.
    Storing counts as ok only on a step that sustained polling, with every RRD file created."""
    return [(s["targets"], not s["polling_saturated"],
             not s["polling_saturated"] and not s["measurements_saturated"]) for s in steps]


def resolution(steps):
    """How far above the reported capacity the first failed load lies, per capacity figure:
    the bound on how far two runs of the same capacity can report apart. None without a
    failed load."""
    results = search_results(steps)
    shares = {}
    for key, index in (("polled_targets_per_s", 1), ("stored_measurements_per_s", 2)):
        low, high = analysis.bracket(results, index)
        shares[key] = high / low - 1 if low and high else None
    return shares


def build_figures(steps, discovery, ingest, reference_targets=1000, node="php"):
    figures = {}
    by_targets = {s["targets"]: s for s in steps}
    results = search_results(steps)
    saturated = [s for s in steps if s["saturated"]]
    first_saturated = min(saturated, key=lambda s: s["targets"]) if saturated else None

    def capacity(key, index, what):
        """The capacity of a search: the value at the last sustained load, the limit from the
        first failed one, which limits that value."""
        low, high = analysis.bracket(results, index)
        if high is None:
            limit = "not saturated"
            why = (f"the ramp ended at {max(by_targets)} targets, its largest step, without "
                   "saturating")
        else:
            # A load measured twice failed on both; for storing, a measurement on which polling
            # held decides it, as storing then failed on its own.
            at_high = [s for s in steps if s["targets"] == high]
            own = [s for s in at_high if index == 2 and not s["polling_saturated"]]
            failed = (own or at_high)[-1]
            limit, why = failed["limited_by"], failed["limit_evidence"]
            if index == 2 and not failed["polling_saturated"]:
                why = (f"the node stored {failed['measurements_per_s']:.0f} updates/s with a "
                       f"backlog of {failed.get('stream_lag_s', 0):.0f} s; {why}")
            elif index == 2:
                why = f"polling saturated first; {why}"
            why = f"at {high} targets the node no longer sustained it, limited by {limit}: {why}"
        if low is None:
            figures[key] = {"value": None, "limited_by": limit,
                            "evidence": f"the node sustained no step of the ramp; {why}"}
            return
        # A load measured twice reports the higher of the measurements that sustained it.
        sustained = [s for s in steps if s["targets"] == low and not s["polling_saturated"]
                     and (index == 1 or not s["measurements_saturated"])]
        top = max(sustained,
                  key=lambda s: s["measurements_per_s"] if index == 2 else s["executions_per_s"])
        value = top["measurements_per_s"] if index == 2 else top["executions_per_s"]
        figures[key] = {"value": value, "limited_by": limit, "targets": low,
                        "evidence": f"{what} at the highest sustained load, {low} targets; {why}"}
        # A capacity the search did not reach is a floor: storing that polling cut short, or a
        # ramp that ended at its largest step. A comparison with another node treats it as one.
        if high is None:
            figures[key]["bound"] = "maximum"
        elif index == 2 and failed["polling_saturated"]:
            figures[key]["bound"] = "polling"
        if "bound" in figures[key]:
            figures[key]["evidence"] = (f"lower bound ({figures[key]['bound']}): "
                                        + figures[key]["evidence"])

    capacity("stored_measurements_per_s", 2,
             "RRD updates rrdcached received, every RRD file created beforehand")
    capacity("polled_targets_per_s", 1, "scenario executions completed")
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
        "cpu_cores_per_1000_targets": ("node_cores", True, (
            "all processes of the node and the rrdcached of its metric store" if node == "rust"
            else "all processes of the node, its Redis instances and rrdcached")),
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
    figures["central_db_changes_per_s"] = ingest_figure(ingest, node)
    return figures


def ingest_figure(ingest, node="php"):
    """The figure changes per second in the central database, from the measurement of the
    ingest: of the PHP node's stream after the push, or of the Rust hub from its first read."""
    if node == "hub":
        how = (f"{ingest.get('drained')} of a backlog of {ingest.get('changes')} changes of one "
               f"node over the hub link stored in {ingest.get('seconds') or 0:.1f} s from the "
               f"hub's first read to its read from the last change, position "
               f"{ingest.get('hub_position')} confirmed by the hub")
    else:
        how = (f"{ingest.get('drained')} of a backlog of {ingest.get('changes')} changes in the "
               f"ingest stream applied in {ingest.get('seconds', 0):.1f} s after the push")
    return {"value": ingest.get("changes_per_s"), "limited_by": ingest["limited_by"],
            "evidence": f"{how}; {ingest['evidence']}"}


def prepare_workdir(base):
    """Creates the working directory of a series, after removing the one of an earlier series.
    It removes only a directory with the marker the harness wrote, so that a mistyped --workdir
    never deletes a directory the harness did not create."""
    if os.path.lexists(base):
        if not os.path.isfile(os.path.join(base, MARKER)):
            raise RuntimeError(f"{base} exists without the marker {MARKER} of the harness; "
                               "remove it by hand or choose another --workdir")
        # A series that died leaves its services behind; they would answer on its sockets.
        # The harness stops only what it started, so it refuses instead of killing them.
        left = naming(base)
        if left:
            raise RuntimeError(f"processes still name {base}: {', '.join(map(str, left))}; "
                               "stop them first")
        log(f"removing the working directory of an earlier series, {base}")
        if not remove_tree(base):
            raise RuntimeError(f"{base} could not be removed")
    os.makedirs(base)
    with open(os.path.join(base, MARKER), "w", encoding="utf-8") as handle:
        handle.write("written by bench/baseline.py; the next series removes this directory\n")


def lock_series(base):
    """Holds <workdir>.lock for the series, so that a second series on the same working
    directory refuses to start instead of removing the first one's directory."""
    handle = open(base.rstrip("/") + ".lock", "w", encoding="utf-8")
    try:
        fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        handle.close()
        raise RuntimeError(f"another run holds {handle.name}") from None
    return handle


def run_series(args):
    """The measurement runs of one command, back to back on one boot, and their comparison:
    each later run against the first (criterion 2), and with --compare the last run against an
    earlier report. Each run has a directory of its own below the working directory; its RRD
    files are removed after it, its logs stay."""
    base = os.path.abspath(args.workdir)
    lock = lock_series(base)
    try:
        prepare_workdir(base)
        if args.node != "hub" and args.only != "ingest":
            check_disk(base, args.max_targets * FILES_PER_TARGET_ESTIMATE, FILE_MIB_ESTIMATE)
        stem, suffix = os.path.splitext(args.out)
        outs = [args.out] if args.runs == 1 else [f"{stem}-{i}{suffix}" for i in
                                                   range(1, args.runs + 1)]
        status = 0
        for index, out in enumerate(outs, 1):
            log(f"measurement run {index} of {len(outs)}")
            measure = run_hub if args.node == "hub" else run
            status |= measure(args, out, os.path.join(base, f"run-{index}"))
            with open(out, encoding="utf-8") as handle:
                if json.load(handle).get("aborted"):
                    log("the run aborted; the series stops without comparing")
                    return 1
        for out in outs[1:]:
            status |= compare_reports(outs[0], out, args.tolerance,
                                      markdown=os.path.splitext(out)[0] + "-compare.md")
        if args.compare:
            status |= compare_reports(args.compare, outs[-1], args.tolerance,
                                      across_boots=args.across_boots)
        if args.compare_build:
            status |= compare_build_reports(
                args.compare_build, outs[-1], args.tolerance, across_boots=args.across_boots,
                markdown=os.path.splitext(outs[-1])[0] + "-builds.md")
        return status
    finally:
        lock.close()


def drain_before(steps, targets):
    """Whether a step waits for the metric store's backlog before its window: not above a load
    whose storing failed for certain (both measurements, the first failed load of the bracket),
    as that backlog would not drain; a single failure, still to be measured again, does not
    count."""
    high = analysis.confirmed_failure(search_results(steps), 2)
    return high is None or targets <= high


def search_capacity(bench, stream, usage, args, intervals, warmup, steps):
    """The ramp: the fixed steps, then growth by --factor until the node no longer sustains a
    step, then bisection down to --resolution (analysis.next_step). Before a step the warm-up
    creates the RRD files of its new targets; after a step that collapsed polling the node is
    restarted, so the next step starts from a node that answers. The steps land in `steps` as
    they are measured, so that a run that aborts still reports them."""
    fixed = [int(s) for s in args.steps.split(",")]
    per_target, have = None, 0
    while True:
        targets = analysis.next_step(fixed, search_results(steps), args.factor,
                                     args.resolution, args.max_targets)
        if targets is None:
            return steps
        if targets > have:
            have = warm_up(bench, have, targets, warmup)
        step = measure_step(bench, stream, usage, targets, intervals, per_target,
                            warmup.get("files_per_target", 0),
                            drain=drain_before(steps, targets))
        if step is None:
            # The node refused the targets: count it as a step it did not sustain.
            step = {"targets": targets, "polling_saturated": True, "saturated": True,
                    "measurements_saturated": True, "limited_by": "cpu",
                    "limit_evidence": "the node did not answer the control socket",
                    "executions_per_s": 0.0, "expected_executions_per_s":
                    analysis.expected_executions_per_s(targets, intervals),
                    "measurements_per_s": 0.0, "failures": 0, "latency_p50_ms": None,
                    "latency_p99_ms": None, "e2e_p50_ms": None, "e2e_p99_ms": None,
                    "files_complete": False, "usage": None}
        steps.append(step)
        if per_target is None and step.get("files_complete"):
            per_target = step["measurements_per_s"] / targets
        if step["polling_saturated"]:
            bench.restart_node()


def run(args, out, workdir):
    started = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")
    os.makedirs(workdir)
    rust = args.node == "rust"
    # The ingest alone, for its comparison with the Rust hub in one window (ticket 05 of the hub).
    only_ingest = args.only == "ingest"
    php = fetch_php_node()
    if rust:
        php = {"rust_node": rust_node_software(args), "php_node_for_the_intervals": php}
    chosen = scenario_intervals()
    intervals = [s["interval"] for s in chosen]
    bench = RustBench(args, workdir) if rust else Bench(args, workdir)
    stream = None
    warmup, steps, discovery, ingest, aborted = {}, [], None, None, None
    try:
        if not rust:
            bench.start_mariadb()
        if not only_ingest:
            log("starting the simulators")
            bench.start_simulators([f"127.0.0.1:{SIM_BASE_PORT + i}"
                                    for i in range(args.max_targets)])
        log(f"starting the {'Rust' if rust else 'PHP'} node")
        bench.configure_node()

        def database():
            if rust:
                return []
            directory = os.path.join(bench.work, "mariadb")
            return [int(open(os.path.join(directory, f), encoding="ascii").read())
                    for f in os.listdir(directory) if f.endswith(".pid")]

        usage = Usage({"node": bench.node_pids,
                       "simulator": lambda: [p.pid for p in bench.simulators],
                       "database": database},
                      bench.work)
        if rust:
            # The Rust node offers no discovery and no central database yet.
            stream = RustStream(bench)
        else:
            # Discovery and ingest run first, on the idle node: a ramp past saturation may
            # leave the PHP node unresponsive.
            if not only_ingest:
                discovery = measure_discovery(bench, usage)
            ingest = measure_ingest(bench, usage)
            stream = None if only_ingest else ResultStream(bench)
        if stream:
            stream.start()
            search_capacity(bench, stream, usage, args, intervals, warmup, steps)
    except (RuntimeError, OSError) as error:
        # A lost restart, a timeout, a service that stopped answering, or a full disk ends the
        # run, not the record of it.
        aborted = f"{type(error).__name__}: {error}"
        log(f"run aborted: {aborted}")
    finally:
        if stream:
            stream.stopping = True
        bench.processes.stop_all()
        reap(bench.work)
        # The RRD files take hundreds of gigabytes; the logs stay for a look after the run.
        data = os.path.join(bench.work, "metrics", "rrdcached", "data")
        if os.path.exists(data):
            log(f"removing the RRD files of the run, {data}")
            remove_tree(data)
    return write_report(args, out, workdir, started, php, chosen, steps, discovery, ingest,
                        warmup, aborted)


def rust_node_software(args):
    """The Rust node's binary, the commit it was built from as `--rust-commit` names it or
    "unknown", and apart from it the checkout the harness ran in. The binary may come from
    another checkout, such as a worktree of the base of a comparison of two builds."""
    return {"binary": os.path.abspath(args.rust_binary),
            "commit": args.rust_commit or "unknown",
            "checkout": first_line(["git", "-C", REPO, "rev-parse", "HEAD"])}


def binary_build(path):
    """How the ELF binary at path is linked: "static" without a program interpreter, as a static
    musl build is, else "dynamic, <interpreter>", which names glibc's or musl's loader. None when
    the file is no little-endian 64-bit ELF or cannot be read."""
    try:
        with open(path, "rb") as handle:
            header = handle.read(64)
            if header[:4] != b"\x7fELF" or header[4:6] != b"\x02\x01":
                return None
            (phoff,) = struct.unpack_from("<Q", header, 0x20)
            size, count = struct.unpack_from("<HH", header, 0x36)
            handle.seek(phoff)
            table = handle.read(size * count)
            for at in range(0, size * count, size):
                if struct.unpack_from("<I", table, at)[0] == 3:  # PT_INTERP
                    (offset,) = struct.unpack_from("<Q", table, at + 8)
                    (length,) = struct.unpack_from("<Q", table, at + 32)
                    handle.seek(offset)
                    loader = handle.read(length).rstrip(b"\0").decode("utf-8", "replace")
                    return f"dynamic, {loader}"
            return "static"
    except (OSError, struct.error):
        return None


def first_line(cmd):
    try:
        return subprocess.run(cmd, capture_output=True, text=True,
                              check=False).stdout.splitlines()[0]
    except (OSError, IndexError):
        return None


NOT_MEASURED = {"limited_by": "not saturated", "evidence": "the run aborted before it",
                "usage": None, "job": {}, "responders": 0}


def write_report(args, out, workdir, started, php, chosen, steps, discovery, ingest, warmup,
                 aborted=None):
    """Writes the JSON and Markdown report of a run, also of one that aborted: then with the
    steps measured so far and the reason under `aborted`. Returns the exit status: 1 for an
    aborted run or a missing figure."""
    discovery = discovery or dict(NOT_MEASURED, addresses_per_s=None)
    ingest = ingest or dict(NOT_MEASURED, changes_per_s=None)
    origins = analysis.scenario_origins(
        scenario_oids(chosen), walk_oids(args.walk) if args.walk else None,
        os.path.basename(args.walk) if args.walk else None)
    report = {
        "started": started,
        "hardware": hardware(workdir),
        "software": {"versions": versions(), "php_node": php},
        "settings": {"steps": args.steps, "factor": args.factor,
                     "resolution": args.resolution, "max_targets": args.max_targets,
                     "reference": args.reference, "warmup_s": args.warmup,
                     "max_warmup_s": args.max_warmup, "warmup_chunk": args.warmup_chunk,
                     "window_s": args.window, "simulators": args.simulators,
                     "changes": args.changes, "walk": args.walk},
        "scenario_origins": origins,
        "steps": steps,
        "discovery": discovery,
        "ingest": ingest,
        "figures": (build_figures(steps, discovery, ingest, args.reference,
                                  getattr(args, "node", "php")) if steps
                    else {"central_db_changes_per_s": ingest_figure(ingest)}
                    if getattr(args, "only", None) == "ingest" else {}),
        "resolution": resolution(steps) if steps else {},
        "warmup": warmup,
        "informational": {
            "rrd_files_created_per_s": (warmup["created"] / warmup["seconds"]
                                        if warmup.get("seconds") else None),
        },
        "notes": [
            "Polled targets per second counts scenario executions, each polling one target "
            "once, at the highest load the node sustained. The ramp grows by a factor of "
            f"{args.factor} above the fixed steps, then bisects between the last sustained and "
            f"the first failed load down to {args.resolution:.0%}.",
            "Stored measurements per second counts the RRD updates rrdcached received at the "
            "highest load the node sustained with polling and storing; a warm-up lets the node "
            "create the RRD files of every target beforehand. The measurement path saturates "
            "when the updates fall below 90 percent of the updates per target of the first "
            "step, or when the metric store lags more than 10 s behind its stream.",
            "The node's own rate of creating RRD files during the warm-up is informational, "
            "not a figure of Q-1.",
            "Scenario latency is the duration the PHP node records per execution in snmp:result.",
            "End-to-end latency runs from the simulator's answer to the trigger on the changed "
            "row, before the transaction of its batch commits.",
            "CPU and memory come from a window of minutes, not from the 24 hours of the "
            "reference; memory is the proportional set size.",
        ],
    }
    if getattr(args, "only", None) == "ingest":
        report["measured"] = ["central_db_changes_per_s"]
        report["notes"].insert(0, "The ingest alone (--only ingest): no discovery and no ramp, "
                               "for the comparison with the Rust hub in one window.")
    if getattr(args, "node", "php") == "rust":
        report["node"] = "rust"
        report["measured"] = list(analysis.RUST_NODE_MEASURED)
        report["notes"].insert(0, "The Rust node: its processes are the node and the rrdcached of "
                               "its metric store. It offers no discovery and no central database "
                               "yet, and records no duration per execution, so those figures stay "
                               "without a value.")
    if aborted:
        report["aborted"] = aborted
        report["notes"].insert(0, f"ABORTED: {aborted}; the report holds the steps measured "
                                  "before.")
    loads = [s["usage"]["other_cores"] for s in steps if s.get("usage")] + [
        part["usage"]["other_cores"] for part in (discovery, ingest) if part.get("usage")]
    other = max(loads) if loads else None
    report["other_load_max_cores"] = other
    if other is not None and other > QUIET_CORES:
        report["notes"].append(
            f"The machine was not quiet: processes outside the benchmark's process tree used up "
            f"to {other:.1f} cores during a measured window; figures of such a run do not "
            "compare.")
    missing = analysis.missing_figures(report)
    if missing:
        report["notes"].append(f"figures without a value: {', '.join(missing)}")
    with open(out, "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=2)
    markdown = os.path.splitext(out)[0] + ".md"
    with open(markdown, "w", encoding="utf-8") as handle:
        handle.write(analysis.render_markdown(report))
    log(f"report: {out} and {markdown}")
    print(analysis.render_markdown(report))
    return 1 if missing or aborted else 0


def compare_reports(first_path, second_path, tolerance, across_boots=False, markdown=None):
    """Prints the deviation of each figure and whether the two reports decide criterion 2;
    0 only when they decide it and every decisive figure is within the tolerance; an
    informative figure is shown with its deviation but not judged. Reports of different
    boots of the host are refused, or with `across_boots` compared without deciding; a run
    that other processes disturbed does not decide it either."""
    with open(first_path, encoding="utf-8") as handle:
        first = json.load(handle)
    with open(second_path, encoding="utf-8") as handle:
        second = json.load(handle)
    same, why = analysis.same_boot(first, second)
    if not same and not across_boots:
        print(f"refused: {why}; two runs decide criterion 2 only on one boot of the host "
              "(pass --across-boots to compare anyway, without deciding it)", file=sys.stderr)
        return 1
    rows = analysis.compare(first, second, tolerance)
    decided, met, reasons = analysis.verdict(first, second, rows, QUIET_CORES, tolerance)
    lines = [f"# {os.path.basename(second_path)} against {os.path.basename(first_path)}", ""]
    if same:
        lines += [f"{why[0].upper()}{why[1:]}.", ""]
    for name, report in (("first", first), ("second", second)):
        shares = report.get("resolution") or {}
        shown = ", ".join(f"{key} {share:.1%}" for key, share in sorted(shares.items())
                          if share is not None)
        if shown:
            lines.append(f"- Resolution of the capacity search, {name} run: {shown}: the first "
                         "failed load lies that far above the reported one.")
    lines += ["", f"| Figure | {os.path.basename(first_path)} | "
              f"{os.path.basename(second_path)} | Deviation | Within | Note |",
              "| --- | ---: | ---: | ---: | --- | --- |"]
    for key, a, b, deviation, within, note in rows:
        shown = "n/a" if deviation is None else f"{deviation:.1%}"
        judged = "informative" if analysis.is_informative(key) else ("yes" if within else "NO")
        lines.append(f"| {key} | {a} | {b} | {shown} | {judged} | {note} |")
    skipped = analysis.not_measured(first, second)
    if skipped:
        lines += ["", f"Not measured by a run, so not judged: {', '.join(skipped)}."]
    lines += ["", f"every decisive figure within {tolerance:.0%}: {'yes' if met else 'no'} "
              "(informative figures are reported, not judged)"]
    if decided:
        lines.append(f"criterion 2: {'met' if met else 'not met'}")
    else:
        lines.append("criterion 2: NOT DECIDED: " + "; ".join(reasons))
    text = "\n".join(lines) + "\n"
    print(text, end="")
    if markdown:
        with open(markdown, "w", encoding="utf-8") as handle:
            handle.write(text)
    return 0 if decided and met else 1


def compare_build_reports(base_path, new_path, tolerance, across_boots=False, markdown=None):
    """Prints the change of each figure of a new build of a node against a base build, apart
    from criterion 2: a figure is judged only in the direction that is worse. 0 only when the
    reports decide and no figure got worse beyond the tolerance or could not be compared; a
    figure that got better is reported and never fails. Reports of different boots are refused,
    or with `across_boots` compared without deciding, as `compare_reports` does."""
    with open(base_path, encoding="utf-8") as handle:
        base = json.load(handle)
    with open(new_path, encoding="utf-8") as handle:
        new = json.load(handle)
    same, why = analysis.same_boot(base, new)
    if not same and not across_boots:
        print(f"refused: {why}; two builds compare only on one boot of the host (pass "
              "--across-boots to compare anyway, without deciding)", file=sys.stderr)
        return 1
    rows = analysis.compare_builds(base, new, tolerance)
    reasons = analysis.undecided(base, new, QUIET_CORES, tolerance)
    worse = [row[0] for row in rows if row[4] == "worse"]
    apart = [row[0] for row in rows if row[4] == "not comparable"]
    lines = [f"# Two builds: {os.path.basename(new_path)} against {os.path.basename(base_path)}",
             "", f"Base {_build(base)}, new {_build(new)}.", "",
             f"Apart from criterion 2, each figure judged only in the direction that is worse: "
             f"worse beyond {tolerance:.0%} fails, better is reported and never fails.", "",
             f"| Figure | {os.path.basename(base_path)} | {os.path.basename(new_path)} | Change | "
             "Judged | Note |", "| --- | ---: | ---: | ---: | --- | --- |"]
    for key, a, b, change, judged, note in rows:
        shown = "n/a" if change is None else f"{change:+.1%}"
        judged = judged.upper() if judged in analysis.BUILDS_FAIL else judged
        lines.append(f"| {key} | {a} | {b} | {shown} | {judged} | {note} |")
    skipped = analysis.not_measured(base, new)
    if skipped:
        lines += ["", f"Not measured by a run, so not judged: {', '.join(skipped)}."]
    lines.append("")
    if worse:
        lines.append(f"two builds: worse beyond {tolerance:.0%}: {', '.join(worse)}")
    if apart:
        lines.append(f"two builds: not comparable: {', '.join(apart)}")
    if not worse and not apart:
        lines.append(f"two builds: no figure got worse beyond {tolerance:.0%}")
    if reasons:
        lines.append("two builds: NOT DECIDED: " + "; ".join(reasons))
    text = "\n".join(lines) + "\n"
    print(text, end="")
    if markdown:
        with open(markdown, "w", encoding="utf-8") as handle:
            handle.write(text)
    return 0 if not reasons and not worse and not apart else 1


def _build(report):
    """The binary and the commit of the build a report measured, as far as it names them. A
    report before 2026-12-31 names under `commit` the checkout the harness ran in, not the
    binary's commit, and has no `checkout` beside it."""
    software = (report.get("software") or {}).get("php_node") or {}
    node = software.get("rust_node") or {}
    binary = node.get("binary", "unknown binary")
    if "checkout" not in node:
        return f"{binary} of an unknown commit"
    return f"{binary} of commit {node.get('commit')}, the harness in {node['checkout']}"


# The figures a Rust run is held to by a ticket so far, by the kind of its report, with the ticket
# that holds it: the Rust node by ticket 13, the Rust hub by ticket 05 of the hub. Each is met when
# the Rust run reaches at least the PHP node's value.
DECISIVE_VERSUS = {"rust": (("stored_measurements_per_s",), "ticket 13"),
                   "hub": (("central_db_changes_per_s",), "ticket 05 of the hub")}
LOWER_IS_BETTER = ("latency", "cores", "memory")


def versus(php_path, rust_path, markdown=None):
    """The figures of a PHP run and a Rust run of one quiet window side by side. A figure that
    DECISIVE_VERSUS holds the kind of the Rust run to, the Rust node or the Rust hub, decides: met
    when the Rust run reaches at least the PHP node's value. The others are shown as information.
    0 when every decisive figure is met and the runs share a boot and were quiet."""
    with open(php_path, encoding="utf-8") as handle:
        php = json.load(handle)
    with open(rust_path, encoding="utf-8") as handle:
        rust = json.load(handle)
    kind = rust.get("node", "rust")
    if kind not in DECISIVE_VERSUS:
        print(f"refused: the second report is of the node {kind!r}, not of a Rust run; the "
              "comparison decides nothing")
        return 1
    decisive, ticket = DECISIVE_VERSUS[kind]
    rows = ["| Figure | PHP | Rust | Rust/PHP | Limited by (PHP / Rust) | Verdict |",
            "| --- | ---: | ---: | ---: | --- | --- |"]
    met = True
    for key, figure in php.get("figures", {}).items():
        other = rust.get("figures", {}).get(key, {})
        a, b = figure.get("value"), other.get("value")
        ratio = f"{b / a:.2f}" if a and b is not None else "n/a"
        if key in decisive:
            ok = a is not None and b is not None and b >= a
            met &= ok
            verdict = "met" if ok else "NOT met"
        elif analysis.is_informative(key):
            verdict = "informative"
        else:
            verdict = f"not judged by {ticket}"
        rows.append(f"| {key} | {analysis._fmt(a)} | {analysis._fmt(b)} | {ratio} | "
                    f"{figure.get('limited_by')} / {other.get('limited_by')} | {verdict} |")
    same_boot, why = analysis.same_boot(php, rust)
    loads = [php.get("other_load_max_cores"), rust.get("other_load_max_cores")]
    quiet = all(load is not None and load <= QUIET_CORES for load in loads)
    # An aborted run decides nothing, though it may hold a figure it measured before.
    aborted = [f"{name} run aborted: {r['aborted']}" for name, r in (("PHP", php), ("Rust", rust))
               if r.get("aborted")]
    title = "PHP node versus Rust hub" if kind == "hub" else "PHP node versus Rust node"
    lines = [f"# {title}", "",
             f"PHP run {php.get('started')}, Rust run {rust.get('started')}; same boot: "
             f"{same_boot} ({why}); foreign load up to {loads[0]} / {loads[1]} cores (quiet at "
             f"{QUIET_CORES}).", *[f"\n{why}; the comparison decides nothing." for why in aborted],
             "", *rows, ""]
    for key in decisive:
        for name, report in (("Rust", rust), ("PHP", php)):
            figure = report.get("figures", {}).get(key, {})
            lines.append(f"{name}, {key}: {figure.get('evidence')}")
            lines.append("")
    if kind == "hub":
        # The hub is compared as it ships (criterion 2) and at the scale of Q-6, or not at all.
        writer = (rust.get("settings") or {}).get("writer")
        durable = hub_durable(writer)
        lines.append(f"Rust hub, its writing connection: {writer}"
                     + ("" if durable else "; not synchronous=FULL as it ships, nor a MySQL "
                        "server that keeps each commit, so the comparison decides nothing"))
        lines.append("")
        scale = rust.get("scale") or {}
        lines.append(f"Rust hub, scale of Q-6: {'held' if scale.get('held') else 'NOT held'}; "
                     f"{scale.get('evidence')}")
        lines.append("")
        met &= durable and bool(scale.get("held"))
    text = "\n".join(lines)
    print(text)
    if markdown:
        with open(markdown, "w", encoding="utf-8") as handle:
            handle.write(text)
    return 0 if met and same_boot and quiet and not aborted else 1


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.command == "run":
        if args.runs < 1 or args.factor <= 1 or args.resolution <= 0:
            parser.error("--runs must be at least 1, --factor above 1, --resolution above 0")
        if args.node != "rust" and (args.rust_commit or args.compare_build):
            parser.error("--rust-commit and --compare-build belong to --node rust")
        os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
        try:
            return run_series(args)
        except RuntimeError as error:
            log(f"refused: {error}")
            return 1
    if args.command == "rebuild":
        return rebuild(args.report)
    if args.command == "versus":
        return versus(args.php, args.rust, args.markdown)
    if args.command == "compare-build":
        return compare_build_reports(args.base, args.new, args.tolerance, args.across_boots,
                                     args.markdown)
    return compare_reports(args.first, args.second, args.tolerance, args.across_boots)


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    run_parser = sub.add_parser("run", help="measure the baseline")
    run_parser.add_argument("--workdir", default="/var/tmp/imedge-bench",
                            help="a short path: rrdcached needs its socket path under 108 bytes; "
                                 "it holds the RRD files, and its file system is the one the "
                                 "free-space check checks")
    run_parser.add_argument("--runs", type=int, default=2,
                            help="measurement runs back to back, each compared with the first")
    run_parser.add_argument("--steps", default="250,500,1000,2000",
                            help="the fixed steps of the ramp, comma-separated")
    run_parser.add_argument("--factor", type=float, default=1.25,
                            help="the growth of each step above the fixed ones, before the "
                                 "bisection")
    run_parser.add_argument("--resolution", type=float, default=0.03,
                            help="the bisection stops when the first failed load is at most "
                                 "this share above the last sustained one")
    run_parser.add_argument("--max-targets", type=int, default=12000,
                            help="the largest step of the ramp")
    run_parser.add_argument("--warmup-chunk", type=int, default=2000,
                            help="targets the warm-up polls at a time to create their RRD files")
    run_parser.add_argument("--warmup", type=float, default=30, help="seconds before a window")
    run_parser.add_argument("--reference", type=int, default=1000,
                            help="the step whose latency, CPU, and memory the report gives")
    run_parser.add_argument("--max-warmup", type=float, default=1800,
                            help="seconds the warm-up of one chunk waits at most for its RRD "
                                 "files, a guard against a node that hangs")
    run_parser.add_argument("--window", type=float, default=60, help="seconds measured per step")
    run_parser.add_argument("--simulators", type=int, default=12,
                            help="snmpsim processes the targets are spread over")
    run_parser.add_argument("--changes", type=int, default=200000,
                            help="changes of the backlog through the ingest")
    run_parser.add_argument("--walk", help="a recorded walk (snmprec) instead of sample data")
    run_parser.add_argument("--node", choices=("php", "rust", "hub"), default="php",
                            help="the node measured: the PHP node, the Rust node of "
                                 "--rust-binary, or the Rust hub of --hub-binary")
    run_parser.add_argument("--only", choices=("ingest",),
                            help="the PHP node: measure the ingest alone")
    run_parser.add_argument("--hub-binary", default=os.path.join(REPO, "target", "release",
                                                                 "imedge-hub"))
    run_parser.add_argument("--hub-store", choices=("sqlite", "mysql"), default="sqlite",
                            help="the hub's store: SQLite as it ships, or MySQL mode on a "
                                 "MariaDB of the run (--hub-binary built with the feature mysql)")
    run_parser.add_argument("--hub-log-bin", action="store_true",
                            help="MySQL mode: the server's binary log on, with sync_binlog=1")
    run_parser.add_argument("--load-binary", default=os.path.join(REPO, "target", "release",
                                                                  "imedge-hub-load"),
                            help="the change sources of the hub, imedge-hub-load")
    run_parser.add_argument("--hub-nodes", type=int, default=100,
                            help="the edge nodes of the hub's load (Q-6)")
    run_parser.add_argument("--hub-rate", type=float, default=1000.0,
                            help="changes per second over all nodes of the hub's load")
    run_parser.add_argument("--hub-seconds", type=int, default=600,
                            help="how long the hub's load runs")
    run_parser.add_argument("--rust-binary", default=os.path.join(REPO, "target", "release",
                                                                  "imedge"),
                            help="an imedge built with the Cargo feature bench")
    run_parser.add_argument("--rust-commit",
                            help="the commit --rust-binary was built from, for its report; "
                                 "without it the report names the commit unknown")
    run_parser.add_argument("--out", default=os.path.join(REPO, ".scratch", "bench",
                                                          "baseline.json"))
    run_parser.add_argument("--compare", help="an earlier report to compare the figures with")
    run_parser.add_argument("--compare-build",
                            help="a report of another build to hold the last run against, apart "
                                 "from criterion 2: a figure worse beyond the tolerance fails, "
                                 "one that got better is reported")
    run_parser.add_argument("--tolerance", type=float, default=0.10)
    run_parser.add_argument("--across-boots", action="store_true",
                            help="compare with a report of another boot, under a flag")
    versus_parser = sub.add_parser("versus", help="the PHP node and the Rust node side by side")
    versus_parser.add_argument("php")
    versus_parser.add_argument("rust")
    versus_parser.add_argument("--markdown")
    builds_parser = sub.add_parser(
        "compare-build", help="a new build against a base build of any one node, each figure "
                              "judged only in the direction that is worse")
    builds_parser.add_argument("base")
    builds_parser.add_argument("new")
    builds_parser.add_argument("--tolerance", type=float, default=0.10)
    builds_parser.add_argument("--across-boots", action="store_true",
                               help="compare reports of different boots, without deciding")
    builds_parser.add_argument("--markdown")
    rebuild_parser = sub.add_parser("rebuild", help="derive the figures of a report again")
    rebuild_parser.add_argument("report")
    compare_parser = sub.add_parser("compare", help="compare the figures of two reports")
    compare_parser.add_argument("first")
    compare_parser.add_argument("second")
    compare_parser.add_argument("--tolerance", type=float, default=0.10)
    compare_parser.add_argument("--across-boots", action="store_true",
                                help="compare reports of different boots, under a flag")
    return parser


def rebuild(path):
    """Derives the figures of a saved report again from its steps, discovery, and ingest."""
    with open(path, encoding="utf-8") as handle:
        report = json.load(handle)
    report["figures"] = build_figures(report["steps"], report["discovery"], report["ingest"],
                                      report["settings"].get("reference", 1000),
                                      report.get("node", "php"))
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(report, handle, indent=2)
    with open(os.path.splitext(path)[0] + ".md", "w", encoding="utf-8") as handle:
        handle.write(analysis.render_markdown(report))
    return 1 if analysis.missing_figures(report) else 0


if __name__ == "__main__":
    sys.exit(main())
