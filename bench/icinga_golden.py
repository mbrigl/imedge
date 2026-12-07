"""Takes the golden files of Icinga performance data from the PHP metrics feature (ticket 10 of
the hub).

    python3 bench/icinga_golden.py --php <dir of the PHP clones> --workdir <dir>

It starts the PHP node with its metrics feature alone, as `bench/rrd_golden.py` does, creates a
metric store, and gives the store the receiver `PerfDataSpool` on a spool directory, as the PHP
hub's store of Icinga performance data has it. It writes a fixed set of spool files, as the
perfdata writer of Icinga 2 rotates them, into that directory, one after the other. Once the
receiver has taken every file and the store has written every update to rrdcached, it writes for
each file the instance it holds, the subject the PHP hub gives its host in the central schema,
the data sources and RRAs of `rrdtool info`, and the rows of `rrdtool fetch` into
`crates/imedge-adapter-icinga/tests/golden/php.spool.json`. The test
`crates/imedge-adapter-icinga/tests/php_parity.rs` hands the same spool files to the Rust hub's
spool receiver and compares (criterion 1 of the ticket).
"""

# Mirrors im-edge/metrics-feature@46e7280: the store's receivers, the receiver PerfDataSpool and its
#   spool directory, the hash ci, and the subject of a host in rrd_file.device_uuid

import argparse
import json
import os
import subprocess
import sys
import time
import types
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
sys.path.insert(0, HERE)

import baseline  # noqa: E402
import phpnode  # noqa: E402
import rrd_golden  # noqa: E402

GOLDEN = os.path.join(REPO, "crates", "imedge-adapter-icinga", "tests", "golden",
                      "php.spool.json")
# A second after a full hour, so that the first update lies after the start of each file.
START = 1795287601
STEPS = 40
STEP = 15
# How many steps one spool file holds.
STEPS_PER_FILE = 4
FETCHES = rrd_golden.FETCHES
# The namespace of the subjects the metrics feature gives a host name that is no UUID.
SUBJECT_NAMESPACE = uuid.UUID("2e012390-58f9-4e84-8d15-ac61fec61ff1")
TARGET_HOST = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e02"


def service(ts, host, desc, command, perfdata):
    return "\t".join([
        "DATATYPE::SERVICEPERFDATA", f"TIMET::{ts}", f"HOSTNAME::{host}",
        f"SERVICEDESC::{desc}", f"SERVICEPERFDATA::{perfdata}",
        f"SERVICECHECKCOMMAND::{command}", "HOSTSTATE::UP", "HOSTSTATETYPE::HARD",
        "SERVICESTATE::OK", "SERVICESTATETYPE::HARD"])


def host(ts, name, command, perfdata):
    return "\t".join([
        "DATATYPE::HOSTPERFDATA", f"TIMET::{ts}", f"HOSTNAME::{name}",
        f"HOSTPERFDATA::{perfdata}", f"HOSTCHECKCOMMAND::{command}", "HOSTSTATE::UP",
        "HOSTSTATETYPE::HARD"])


def lines_at(k):
    """The lines of the spool at step `k`: a host check, gauges with units, quoted labels, a
    counter that falls once, the labels of check_multi with a plain label after them, two long
    labels that shorten to one name, an exponent, a negative value, an empty value, and three
    lines the metrics feature drops whole: one whose empty value takes the next label as its
    value, one with an unknown value, and one without a data type."""
    ts = START + k * STEP
    return [
        host(ts, "web01", "hostalive",
             f"rta={0.25 + (k % 7) * 0.125}ms;3000.000;5000.000;0; pl={k % 3}%;80;100;0;100 "
             f"rtmax={1 + k % 5}.5ms;;;;"),
        service(ts, "web01", "Memory Usage", "check_snmp",
                f"'Memory in Byte'={32477061 + k * 1024};46930330;53634662 "
                f"\"swap used\"={k * 7}B;;;0;"),
        service(ts, TARGET_HOST, "if traffic", "check_nwc",
                f"inOctets={1_000_000 + k * k * 1500}c outOctets="
                f"{2_000_000 + k * 900 - (500_000 if k == 20 else 0)}c"),
        service(ts, "web01", "interfaces", "check_multi",
                f"interfaces::check_multi::plugins={38 + k % 2} "
                f"GigabitEthernet1-0-1::check_snmp::inOctets={4_636_934_887 + k * 3000}c "
                f"GigabitEthernet1-0-1::check_snmp::outOctets={5_313_497_289 + k * 2000}c "
                f"uptime={22088146 + k * STEP}s"),
        service(ts, "web01", "disk", "check_disk",
                f"/var/lib/very-long-path-a={10_000 + k}B;;;0;100000 "
                f"/var/lib/very-long-path-b={20_000 + 2 * k}B;;;0;100000"),
        service(ts, "db 02", "load", "check_load",
                f"load1={1 + k % 4}.5e1;5;10;0 temp=-{k % 9}.25 ratio={k}.0625 empty="),
        service(ts, "db 02", "swallowed", "check_load", f"empty= ratio={k}"),
        service(ts, "web01", "flaky", "check_flaky", "value=U"),
        f"TIMET::{ts}\tHOSTNAME::web01\tSERVICEPERFDATA::lost=1",
    ]


def spool_files():
    """The spool files by name, each holding the lines of `STEPS_PER_FILE` steps, named as the
    perfdata writer of Icinga 2 rotates them: by the second of the rotation."""
    files = {}
    for first in range(0, STEPS, STEPS_PER_FILE):
        lines = []
        for k in range(first, min(first + STEPS_PER_FILE, STEPS)):
            lines.extend(lines_at(k))
        name = f"service-perfdata.{START + (first + STEPS_PER_FILE) * STEP}"
        files[name] = "".join(line + "\n" for line in lines)
    return files


def subject(hostname):
    """The subject of a host in the central schema: its name where it is a UUID, otherwise the
    UUID of version 5 of its name."""
    try:
        return str(uuid.UUID(hostname)) if len(hostname) == 36 else str(
            uuid.uuid5(SUBJECT_NAMESPACE, hostname))
    except ValueError:
        return str(uuid.uuid5(SUBJECT_NAMESPACE, hostname))


def aliases(config):
    """The name of the value of each data source whose name differs from it."""
    mapped = config["dsMap"] if isinstance(config["dsMap"], dict) else {}
    return {name: value for value, name in mapped.items()}


def fetches(path, cwd):
    end = START + (STEPS - 1) * STEP
    result = {}
    for cf, resolution in FETCHES:
        out = rrd_golden.rrdtool(["fetch", path, cf, "-r", str(resolution), "-s",
                                  str(START - 600), "-e", str(end)], cwd)
        result[f"{cf}/{resolution}"] = [line for line in out.splitlines() if line.strip()]
    return result


def capture(workdir):
    baseline.prepare_workdir(workdir)
    bench = baseline.Bench(types.SimpleNamespace(walk=None, simulators=1), workdir)
    try:
        features = os.path.join(bench.home, ".imedge", "features-enabled")
        os.makedirs(features)
        os.makedirs(os.path.join(bench.home, ".imedge", "feature"))
        os.symlink(os.path.join(baseline.CACHE, "metrics-feature"),
                   os.path.join(features, "metrics"))
        bench.start_node()
        store = os.path.join(workdir, "metrics")
        bench.rpc_when_ready("metrics.createStore", ["icinga", store])
        bench.stop_node()
        spool = os.path.join(workdir, "spool")
        os.makedirs(spool)
        config_path = os.path.join(store, ".icinga-metrics", "metric-store.json")
        with open(config_path, encoding="utf-8") as handle:
            config = json.load(handle)
        config["receivers"] = {"0d3d6c0e-2f5b-4b7e-9a7c-6c1f2b3d4e5f": {
            "name": "spool", "enabled": True, "implementation": "PerfDataSpool",
            "settings": {"spool-directory": spool}}}
        with open(config_path, "w", encoding="utf-8") as handle:
            json.dump(config, handle)
        # The node starts the processes and the receivers of a store it finds at its start.
        bench.start_node()
        redis_socket = os.path.join(store, "redis", "redis.sock")
        baseline.wait_for(lambda: os.path.exists(redis_socket), 60, "the Redis of the store")
        rrdcached = os.path.join(store, "rrdcached", "rrdcached.sock")
        baseline.wait_for(lambda: os.path.exists(rrdcached), 60, "the rrdcached of the store")
        files = spool_files()
        # One file after the other, as the perfdata writer rotates them; the receiver deletes
        # each file it has read.
        for name, content in files.items():
            temporary = os.path.join(spool, "service-perfdata")
            with open(temporary, "w", encoding="utf-8") as handle:
                handle.write(content)
            os.rename(temporary, os.path.join(spool, name))
            baseline.wait_for(lambda: not os.path.exists(os.path.join(spool, name)), 60,
                              f"the receiver to read {name}")
        redis = phpnode.Redis(redis_socket)
        try:
            def all_written():
                deferred = redis.command("HKEYS", "metrics:deferred-ci") or []
                if deferred:
                    return False
                last = redis.command("GET", "metrics:stream-last-pos")
                try:
                    info = redis.command("XINFO", "STREAM", "metrics:stream")
                except phpnode.RpcError:
                    return False
                fields = dict(zip(info[0::2], info[1::2]))
                return last is not None and last == fields.get(b"last-generated-id")

            baseline.wait_for(all_written, 300, "the files and updates of the store")
            time.sleep(5)
            baseline.wait_for(all_written, 60, "the last updates of the store")
            flat = redis.command("HGETALL", "metrics:ci")
        finally:
            redis.close()
        subprocess.run(["rrdtool", "flushcached", "--daemon", f"unix:{rrdcached}",
                        *[json.loads(v)["filename"] for v in flat[1::2]]],
                       cwd=os.path.join(store, "rrdcached", "data"), check=True)
        data = os.path.join(store, "rrdcached", "data")
        recorded = []
        for key, value in zip(flat[0::2], flat[1::2]):
            hostname, subject_name, instance, tags = json.loads(key)
            # The store also holds the node's measurements of itself and of the receiver.
            if not isinstance(tags, dict) or "check_command" not in tags:
                continue
            config = json.loads(value)
            filename = config["filename"]
            recorded.append({
                "host": hostname, "service": subject_name, "instance": instance,
                "check_command": tags["check_command"], "subject": subject(hostname),
                # dsNames names the data sources of the file, and dsMap gives the name of the
                # value each holds the data source's name for.
                "data_sources": [[n, aliases(config).get(n, n)] for n in config["dsNames"]],
                "info": rrd_golden.file_info(filename, data),
                "fetch": fetches(filename, data)})
        recorded.sort(key=lambda f: (f["host"], f["service"] or "", f["instance"] or ""))
        with open(os.path.join(workdir, "node.log"), encoding="utf-8", errors="replace") as log:
            failed = [line.strip() for line in log if "Metrics error" in line]
        return {"start": START, "step": STEP, "steps": STEPS, "spool": files,
                "failed_lines_logged": len(failed), "files": recorded}
    finally:
        bench.processes.stop_all()
        baseline.reap(workdir, grace=10)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--php", default=baseline.CACHE,
                        help="the clones of the PHP repositories with their vendor directories")
    parser.add_argument("--workdir", default="/var/tmp/imedge-icinga-golden")
    args = parser.parse_args(argv)
    baseline.CACHE = os.path.abspath(args.php)
    with open(os.path.join(HERE, "php-node.json"), encoding="utf-8") as handle:
        pins = json.load(handle)["repositories"]
    golden = {"php": pins, **capture(args.workdir)}
    os.makedirs(os.path.dirname(GOLDEN), exist_ok=True)
    with open(GOLDEN, "w", encoding="utf-8") as handle:
        json.dump(golden, handle, indent=1)
        handle.write("\n")
    baseline.log(f"wrote {GOLDEN}: {len(golden['files'])} files")


if __name__ == "__main__":
    main()
