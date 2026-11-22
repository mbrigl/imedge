"""Takes the golden file of the metric store from the PHP node (ticket 13-metric-store).

    python3 bench/rrd_golden.py --php <dir of the PHP clones> --workdir <dir>

It starts the PHP node with its metrics feature alone, as `bench/baseline.py` starts it, creates
the metric store `snmp`, and hands the store a fixed sequence of measurements the way the snmp
feature hands them: through the store's Lua script `shipMeasurements` in its Redis. Once the
store has created the RRD file of each measured instance and sent every update on to
rrdcached, it writes, for each file, the data sources and RRAs of `rrdtool info` and the rows of
`rrdtool fetch` into `crates/imedge-adapter-rrd/tests/golden/php.fetch.json`. The test
`crates/imedge-adapter-rrd/tests/php_parity.rs` stores the same sequence through the Rust metric
store and compares (criterion 1 of the ticket). It reads no file of the PHP node but the Lua
scripts it hands to Redis, as the node does: what it records is what the node did.
"""

# LICENSE-PENDING(im-edge/node@65f829b): interface — the home directory layout and the control socket
# LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — metrics.createStore, the Redis and rrdcached of a store, the script shipMeasurements and its measurement format, and the hash ci

import argparse
import json
import os
import re
import subprocess
import sys
import time
import types

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
sys.path.insert(0, HERE)

import baseline  # noqa: E402
import phpnode  # noqa: E402

GOLDEN = os.path.join(REPO, "crates", "imedge-adapter-rrd", "tests", "golden", "php.fetch.json")
DEVICE = "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e02"
# A second after a full hour, so that the first update lies after the start of each file.
START = 1795287601
STEPS = 40
STEP = 15
# How the fetches read each file: consolidation function and resolution.
FETCHES = [("AVERAGE", 1), ("AVERAGE", 15), ("MAX", 15), ("MIN", 300)]


def sequence():
    """The measurements, as the Rust test reads them: metric, instance, value name, kind, time,
    and value. Counters grow, a gauge varies, one value is left out once, and a counter falls
    once, so that the minimum of a counter's data source shows."""
    rows = []
    for k in range(STEPS):
        ts = START + k * STEP
        rows.append(["if_traffic", "1", "ifInOctets", "derive", ts, 1_000_000 + k * k * 1500])
        if k != 7:
            rows.append(["if_traffic", "1", "ifOutOctets", "derive", ts, 2_000_000 + k * 900])
        rows.append(["entity_sensor", "20", "sensorValue", "gauge", ts, 40 + (k * 7) % 13 + 0.25])
        rows.append(["if_error", "3", "ifInErrors", "counter", ts, 500 + k * 3 - (200 if k == 20 else 0)])
    return rows


def as_php(rows):
    """The measurements as the snmp feature serializes them: the instance as JSON text, the
    time, and each value by its name with its type."""
    grouped = {}
    for metric, instance, name, kind, ts, value in rows:
        key = (metric, instance, ts)
        grouped.setdefault(key, {})[name] = [name, value, kind.upper(), None]
    return [json.dumps([json.dumps([DEVICE, metric, instance, []], separators=(",", ":")), ts, values],
                       separators=(",", ":"))
            for (metric, instance, ts), values in grouped.items()]


def lua_script(lua_dir, name, loaded=None):
    """The script with each `require` replaced by the library once, as the node loads it."""
    loaded = set() if loaded is None else loaded
    for directory in (lua_dir, os.path.join(lua_dir, "lib")):
        path = os.path.join(directory, f"{name}.lua")
        if os.path.exists(path):
            with open(path, encoding="utf-8") as handle:
                text = handle.read()
            break
    else:
        raise RuntimeError(f"no Lua script {name}")

    def replace(match):
        package = match.group(3)
        if package in loaded:
            return ""
        loaded.add(package)
        return lua_script(lua_dir, package, loaded)

    return re.sub(r"""^(\s*require\(\s*)(['"])((?:lib/)?[a-z0-9]+)(\2\s*\);?)""", replace, text,
                  flags=re.M | re.I)


def rrdtool(args, cwd):
    return subprocess.run(["rrdtool", *args], cwd=cwd, check=True, capture_output=True,
                          text=True, env=dict(os.environ, TZ="UTC", LC_ALL="C")).stdout


def file_info(path, cwd):
    data_sources, rras = {}, {}
    for line in rrdtool(["info", path], cwd).splitlines():
        key, _, value = line.partition(" = ")
        value = value.strip('"')
        match = re.match(r"ds\[(.+)\]\.(index|type|minimal_heartbeat|min|max)$", key)
        if match:
            data_sources.setdefault(match.group(1), {})[match.group(2)] = value
        match = re.match(r"rra\[(\d+)\]\.(cf|rows|pdp_per_row|xff)$", key)
        if match:
            rras.setdefault(int(match.group(1)), {})[match.group(2)] = value
        if key == "step":
            step = value
    ordered = sorted(data_sources.items(), key=lambda item: int(item[1]["index"]))
    return {"step": step,
            "data_sources": [[n, d["type"], d["minimal_heartbeat"], d["min"], d["max"]]
                             for n, d in ordered],
            "rras": [[r["cf"], r["pdp_per_row"], r["rows"], r["xff"]] for _, r in sorted(rras.items())]}


def fetches(path, cwd):
    end = START + (STEPS - 1) * STEP
    result = {}
    for cf, resolution in FETCHES:
        out = rrdtool(["fetch", path, cf, "-r", str(resolution), "-s", str(START - 600),
                       "-e", str(end)], cwd)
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
        bench.rpc_when_ready("metrics.createStore", ["snmp", store])
        # The node starts the processes of a store it finds registered at its start.
        bench.stop_node()
        bench.start_node()
        redis_socket = os.path.join(store, "redis", "redis.sock")
        baseline.wait_for(lambda: os.path.exists(redis_socket), 60, "the Redis of the store")
        rrdcached = os.path.join(store, "rrdcached", "rrdcached.sock")
        baseline.wait_for(lambda: os.path.exists(rrdcached), 60, "the rrdcached of the store")
        script = lua_script(os.path.join(baseline.CACHE, "metrics-feature", "lua"),
                            "shipMeasurements")
        rows = sequence()
        measurements = as_php(rows)
        redis = phpnode.Redis(redis_socket)
        try:
            redis.command("EVAL", script, len(measurements), *measurements)
            keys = {json.dumps([DEVICE, m, i, []], separators=(",", ":")) for m, i, *_ in rows}

            def all_written():
                flat = redis.command("HGETALL", "metrics:ci") or []
                known = {k.decode() for k in flat[0::2]}
                deferred = {k.decode() for k in (redis.command("HKEYS", "metrics:deferred-ci")
                                                 or [])}
                if not keys <= known or keys & deferred:
                    return False
                last = redis.command("GET", "metrics:stream-last-pos")
                try:
                    info = redis.command("XINFO", "STREAM", "metrics:stream")
                except phpnode.RpcError:
                    return False
                fields = dict(zip(info[0::2], info[1::2]))
                return last is not None and last == fields.get(b"last-generated-id")

            baseline.wait_for(all_written, 300, "the files and updates of the store")
            # The update handler reads the stream in batches; one more look after a pause.
            time.sleep(5)
            baseline.wait_for(all_written, 60, "the last updates of the store")
            flat = redis.command("HGETALL", "metrics:ci")
        finally:
            redis.close()
        subprocess.run(["rrdtool", "flushcached", "--daemon", f"unix:{rrdcached}",
                        *[json.loads(v)["filename"] for v in flat[1::2]]],
                       cwd=os.path.join(store, "rrdcached", "data"), check=True)
        data = os.path.join(store, "rrdcached", "data")
        files = {}
        for key, value in zip(flat[0::2], flat[1::2]):
            device, metric, instance, _tags = json.loads(key)
            # The store also holds the node's measurements of itself.
            if device != DEVICE:
                continue
            filename = json.loads(value)["filename"]
            files[f"{metric}/{instance}"] = {"info": file_info(filename, data),
                                             "fetch": fetches(filename, data)}
        return {"measurements": rows, "files": files}
    finally:
        bench.processes.stop_all()
        baseline.reap(workdir, grace=10)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--php", default=baseline.CACHE,
                        help="the clones of the PHP repositories with their vendor directories")
    parser.add_argument("--workdir", default="/var/tmp/imedge-rrd-golden")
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
