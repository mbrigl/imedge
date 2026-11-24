"""Takes the golden files of the SNMP scenarios from the PHP node (ticket 10-snmp-scenarios).

    python3 bench/golden.py --php <dir of the PHP clones> --workdir <dir> WALK.snmprec...

For each recorded walk it starts MariaDB with the central schema, snmpsim serving the walk, and
the PHP node with its snmp, metrics, and inventory features, as `bench/baseline.py` does, and
hands the node one target with the walk. After the scheduled scenarios have run at least once it
reads, for that target:

- the change stream entries the node wrote, in table, action, key, key properties, checksum,
  and value, into `crates/imedge-adapter-php-hub/tests/golden/<walk>.entries.json`;
- the first measurement of each measured instance, with the name and type of each data source,
  into `crates/imedge-domain/tests/golden/<walk>.measurements.json`.

With `--sequence` it records instead how the node's entries change (ticket 11-state-store-and-
stream): the node polls the first walk, then each further walk in turn, then nothing while the
simulator is stopped, then the last walk again. It keeps every entry of the tables of the target's
health, its system, and its interfaces' status, whose scenarios poll within a minute, into
`<first walk>.sequence.entries.json`, with the walks, the seconds of each phase, and the position
at which each phase began in the header.

It prints how far apart the executions of each scenario were. It reads no scenario file of the
PHP node: what it records is what the node did.

With `--on-request NAME...` it records instead the scenarios the scheduler of the PHP node does
not run (ticket 28-php-catalogue-scenarios-parity). The node runs each named scenario on request
through `snmp.scenario`, and the script appends the answer to the stream `snmp:result` as the
node's poller does with the answer of a scheduled scenario, so that the node's result handler
writes its entries and measurements. Of these it keeps the entries of the tables and the
measurements of the metrics the named scenarios' definitions name, into
`<walk>.on-request.entries.json` and `<walk>.on-request.measurements.json`, with the names in
the header.
"""

# LICENSE-PENDING(im-edge/node@65f829b): interface — the node's Redis and its change stream db-stream-<node>
# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the Redis stream snmp:result and the target format
# LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — the hash ci, the stream metrics:stream, and the RRD entries of the change stream

import argparse
import collections
import json
import os
import shutil
import sys
import time
import types
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
sys.path.insert(0, HERE)

import baseline  # noqa: E402

ENTRIES = os.path.join(REPO, "crates", "imedge-adapter-php-hub", "tests", "golden")
MEASUREMENTS = os.path.join(REPO, "crates", "imedge-domain", "tests", "golden")
# The tables of RRD files belong to the metric store, not to the scenarios.
RRD_PREFIX = "rrd_"


def text(value):
    if isinstance(value, bytes):
        return value.decode("utf-8")
    if isinstance(value, list):
        return [text(v) for v in value]
    return value


def fields(flat):
    return dict(zip(flat[0::2], flat[1::2]))


def capture(walk, workdir, port, wait):
    args = types.SimpleNamespace(walk=walk, simulators=1)
    baseline.prepare_workdir(workdir)
    bench = baseline.Bench(args, workdir)
    try:
        bench.start_mariadb()
        bench.start_simulators([f"127.0.0.1:{port}"])
        bench.configure_node()
        target = str(uuid.uuid5(baseline.NAMESPACE, "golden-target"))
        targets = {target: {"identifier": target, "address": f"127.0.0.1:{port}",
                            "credentialUuid": bench.credentials["public"]}}
        baseline.retry_while_no_credential(
            lambda: bench.rpc("snmp.setKnownTargets", [targets]), "snmp.setKnownTargets")
        time.sleep(wait)
        node = bench.redis()
        store = bench.store_redis()
        stream = text(node.command("XRANGE", f"db-stream-{bench.node_uuid}", "-", "+"))
        results = text(node.command("XRANGE", "snmp:result", "-", "+"))
        files = text(store.command("HGETALL", "ci"))
        updates = text(store.command("XRANGE", "metrics:stream", "-", "+"))
        return bench.node_uuid, target, stream, results, files, updates
    finally:
        bench.processes.stop_all()


# The tables whose scenarios poll within a minute: sysInfo every 10 s, interfaceStatus every 60 s,
# and the health the poller writes.
SEQUENCE_TABLES = ("snmp_target_health", "snmp_system_info", "snmp_interface_status")


def capture_sequence(walks, workdir, port, wait, outage):
    """Polls each walk for `wait` seconds in turn, then none for `outage` seconds, then the last
    walk again; returns the node, the target, the entries, and the phases."""
    args = types.SimpleNamespace(walk=walks[0], simulators=1)
    baseline.prepare_workdir(workdir)
    bench = baseline.Bench(args, workdir)
    endpoint = f"127.0.0.1:{port}"
    try:
        bench.start_mariadb()
        bench.start_simulators([endpoint])
        bench.configure_node()
        target = str(uuid.uuid5(baseline.NAMESPACE, "golden-target"))
        targets = {target: {"identifier": target, "address": endpoint,
                            "credentialUuid": bench.credentials["public"]}}
        baseline.retry_while_no_credential(
            lambda: bench.rpc("snmp.setKnownTargets", [targets]), "snmp.setKnownTargets")
        node = bench.redis()
        stream_name = f"db-stream-{bench.node_uuid}"

        def last():
            entries = text(node.command("XREVRANGE", stream_name, "+", "-", "COUNT", "1"))
            return entries[0][0] if entries else "0-0"

        def serve(walk):
            for process in bench.simulators:
                bench.processes.stop(process)
            bench.processes.started = [p for p in bench.processes.started
                                       if p[0] not in bench.simulators]
            bench.simulators = []
            if walk is not None:
                bench.args.walk = walk
                shutil.rmtree(os.path.join(bench.work, "sim"), ignore_errors=True)
                bench.start_simulators([endpoint])

        phases = [{"walk": os.path.basename(walks[0]), "seconds": wait, "after": "0-0"}]
        print(f"polling {os.path.basename(walks[0])} for {wait} s")
        time.sleep(wait)
        for walk in walks[1:] + [None, walks[-1]]:
            name = os.path.basename(walk) if walk else None
            seconds = wait if walk else outage
            phases.append({"walk": name, "seconds": seconds, "after": last()})
            serve(walk)
            print(f"polling {name or 'no simulator'} for {seconds} s")
            time.sleep(seconds)
        stream = text(node.command("XRANGE", stream_name, "-", "+"))
        positions = [position for position, flat in stream
                     if fields(flat)["table"] in SEQUENCE_TABLES
                     and fields(flat)["key"].startswith(target)]
        entries = [{"position": position, **e} for position, e in zip(
            positions, (e for e in entries_of(stream, target) if e["table"] in SEQUENCE_TABLES))]
        return bench.node_uuid, target, entries, phases
    finally:
        bench.processes.stop_all()


def capture_on_request(walk, workdir, port, names, settle):
    """Runs each named scenario on request and hands its answer to the node's result handler."""
    args = types.SimpleNamespace(walk=walk, simulators=1)
    baseline.prepare_workdir(workdir)
    bench = baseline.Bench(args, workdir)
    try:
        bench.start_mariadb()
        bench.start_simulators([f"127.0.0.1:{port}"])
        bench.configure_node()
        address = f"127.0.0.1:{port}"
        target = str(uuid.uuid5(baseline.NAMESPACE, "golden-target"))
        targets = {target: {"identifier": target, "address": address,
                            "credentialUuid": bench.credentials["public"]}}
        baseline.retry_while_no_credential(
            lambda: bench.rpc("snmp.setKnownTargets", [targets]), "snmp.setKnownTargets")
        node = bench.redis()
        # The result handler knows the target once a result of a scheduled scenario of it
        # reached the stream.
        baseline.wait_for(lambda: any(fields(flat)["target"] == target for _id, flat in text(
            node.command("XRANGE", "snmp:result", "-", "+"))), 120, "a scheduled result")
        definitions = bench.rpc("snmp.getScenarioDefinitions").values()
        by_name = {d["name"]: d for d in definitions}
        tables, metrics = set(), set()
        for name in names:
            definition = by_name[name]
            if definition.get("dbTable"):
                tables.add(definition["dbTable"][0])
            if definition.get("measurement"):
                metrics.add(definition["measurement"][0])
            response = bench.rpc("snmp.scenario", {
                "credentialUuid": bench.credentials["public"], "address": address, "name": name})
            node.command("XADD", "snmp:result", "*", "scenario", definition["uuid"],
                         "target", target, "response", json.dumps(response))
        time.sleep(settle)
        stream = text(node.command("XRANGE", f"db-stream-{bench.node_uuid}", "-", "+"))
        store = bench.store_redis()
        files = text(store.command("HGETALL", "ci"))
        updates = text(store.command("XRANGE", "metrics:stream", "-", "+"))
        # The key of an entry of cdpConfig, cdpCache, and bgp4Peers does not start with the
        # target, whose definitions name their key properties by position; the walk has one
        # target, so the table alone selects.
        entries = [e for e in entries_of(stream, None) if e["table"] in tables]
        measurements = [m for m in measurements_of(stream, files, updates, target)
                        if m["metric"] in metrics]
        return bench.node_uuid, target, entries, measurements
    finally:
        bench.processes.stop_all()


def entries_of(stream, target):
    out = []
    for _id, flat in stream:
        entry = fields(flat)
        if entry["table"].startswith(RRD_PREFIX) or not entry["key"].startswith(target or ""):
            continue
        out.append({"table": entry["table"], "action": entry["action"], "key": entry["key"],
                    "keyProperties": json.loads(entry["keyProperties"]),
                    "checksum": entry.get("checksum"), "value": entry.get("value")})
    return out


def measurements_of(stream, files, updates, target):
    types_of = {}
    lists = {}
    for _id, flat in stream:
        entry = fields(flat)
        value = json.loads(entry["value"])
        if entry["table"] == "rrd_datasource":
            lists.setdefault(value["datasource_list_uuid"], {})[value["datasource_name"]] = \
                value["datasource_type"]
        elif entry["table"] == "rrd_file":
            types_of[value["filename"]] = value["rrd_datasource_list_checksum"]
    instances = {}
    for key, info in zip(files[0::2], files[1::2]):
        ci = json.loads(key)
        if ci[0] == target:
            instances[json.loads(info)["filename"]] = (ci, json.loads(info)["dsNames"])
    out = {}
    for _id, flat in updates:
        filename, values = fields(flat)["update"].split(" ", 1)
        if filename not in instances:
            continue
        ci, names = instances[filename]
        ident = (ci[1], ci[2], json.dumps(ci[3]))
        if ident in out:
            continue
        numbers = values.split(":")[1:]
        kinds = lists[types_of[filename]]
        out[ident] = {"metric": ci[1], "instance": ci[2], "tags": ci[3],
                      "values": [{"name": n, "type": kinds[n], "value": v}
                                 for n, v in zip(names, numbers)]}
    return [out[k] for k in sorted(out)]


def intervals(results):
    seen = collections.defaultdict(list)
    for entry_id, flat in results:
        seen[fields(flat)["scenario"]].append(int(entry_id.split("-")[0]))
    for scenario, times in sorted(seen.items()):
        gaps = sorted({round((b - a) / 1000) for a, b in zip(times, times[1:])})
        print(f"  scenario {scenario}: {len(times)} executions, seconds apart: {gaps}")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--php", required=True, help="the directory of the PHP clones")
    parser.add_argument("--workdir", required=True)
    parser.add_argument("--port", type=int, default=27001)
    parser.add_argument("--wait", type=int, default=450,
                        help="seconds the node polls before the capture")
    parser.add_argument("--on-request", nargs="+", metavar="NAME",
                        help="scenarios the node runs on request instead of on its schedule")
    parser.add_argument("--settle", type=int, default=20,
                        help="seconds the result handler takes for the answers on request")
    parser.add_argument("--sequence", action="store_true",
                        help="record the changes of the entries over the walks in turn")
    parser.add_argument("--outage", type=int, default=40,
                        help="seconds without a simulator in a sequence")
    parser.add_argument("walks", nargs="+")
    args = parser.parse_args(argv)
    baseline.CACHE = os.path.abspath(args.php)
    with open(os.path.join(HERE, "php-node.json"), encoding="utf-8") as handle:
        commits = json.load(handle)["repositories"]
    if args.sequence:
        walks = [os.path.abspath(w) for w in args.walks]
        name = os.path.basename(walks[0]).removesuffix(".snmprec")
        node, target, entries, phases = capture_sequence(
            walks, args.workdir, args.port, args.wait, args.outage)
        header = {"walks": [os.path.basename(w) for w in walks], "php": commits, "node": node,
                  "target": target, "phases": phases}
        write(ENTRIES, f"{name}.sequence.entries.json", header, "entries", entries)
        return
    for walk in args.walks:
        name = os.path.basename(walk).removesuffix(".snmprec")
        if args.on_request:
            print(f"{name}: running {len(args.on_request)} scenarios on request")
            node, target, entries, measurements = capture_on_request(
                os.path.abspath(walk), args.workdir, args.port, args.on_request, args.settle)
            header = {"walk": f"{name}.snmprec", "php": commits, "node": node, "target": target,
                      "scenarios": args.on_request}
            write(ENTRIES, f"{name}.on-request.entries.json", header, "entries", entries)
            write(MEASUREMENTS, f"{name}.on-request.measurements.json", header, "measurements",
                  measurements)
            continue
        print(f"{name}: polling for {args.wait} s")
        node, target, stream, results, files, updates = capture(
            os.path.abspath(walk), args.workdir, args.port, args.wait)
        intervals(results)
        header = {"walk": f"{name}.snmprec", "php": commits, "node": node, "target": target}
        for directory, key, data in (
                (ENTRIES, "entries", entries_of(stream, target)),
                (MEASUREMENTS, "measurements", measurements_of(stream, files, updates, target))):
            write(directory, f"{name}.{key}.json", header, key, data)


def deviating(path, entries):
    """The entries with the marks of deviation the file at `path` holds: an entry equal to the PHP
    form a mark holds becomes the adapter's form with its mark again."""
    try:
        with open(path, encoding="utf-8") as handle:
            marked = [e for e in json.load(handle).get("entries", []) if "deviation" in e]
    except FileNotFoundError:
        return entries
    out = []
    for entry in entries:
        for mark in marked:
            php = mark["deviation"]["php"]
            if (entry["table"], entry["key"], entry["action"]) == (
                    mark["table"], mark["key"], mark["action"]) and (
                    entry.get("checksum"), entry.get("value")) == (
                    php.get("checksum"), php.get("value")):
                entry = mark
                break
        out.append(entry)
    return out


def write(directory, filename, header, key, data):
    os.makedirs(directory, exist_ok=True)
    if key == "entries":
        data = deviating(os.path.join(directory, filename), data)
    with open(os.path.join(directory, filename), "w", encoding="utf-8") as handle:
        json.dump({**header, key: data}, handle, indent=1, ensure_ascii=False)
        handle.write("\n")


if __name__ == "__main__":
    main()
