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

It prints how far apart the executions of each scenario were. It reads no scenario file of the
PHP node: what it records is what the node did.
"""

# LICENSE-PENDING(im-edge/node@65f829b): interface — the node's Redis and its change stream db-stream-<node>
# LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the Redis stream snmp:result and the target format
# LICENSE-PENDING(im-edge/metrics-feature@46e7280): interface — the hash ci, the stream metrics:stream, and the RRD entries of the change stream

import argparse
import collections
import json
import os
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


def entries_of(stream, target):
    out = []
    for _id, flat in stream:
        entry = fields(flat)
        if entry["table"].startswith(RRD_PREFIX) or not entry["key"].startswith(target):
            continue
        out.append({"table": entry["table"], "action": entry["action"], "key": entry["key"],
                    "keyProperties": json.loads(entry["keyProperties"]),
                    "checksum": entry.get("checksum"), "value": entry["value"]})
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
    parser.add_argument("walks", nargs="+")
    args = parser.parse_args(argv)
    baseline.CACHE = os.path.abspath(args.php)
    with open(os.path.join(HERE, "php-node.json"), encoding="utf-8") as handle:
        commits = json.load(handle)["repositories"]
    for walk in args.walks:
        name = os.path.basename(walk).removesuffix(".snmprec")
        print(f"{name}: polling for {args.wait} s")
        node, target, stream, results, files, updates = capture(
            os.path.abspath(walk), args.workdir, args.port, args.wait)
        intervals(results)
        header = {"walk": f"{name}.snmprec", "php": commits, "node": node, "target": target}
        for directory, key, data in (
                (ENTRIES, "entries", entries_of(stream, target)),
                (MEASUREMENTS, "measurements", measurements_of(stream, files, updates, target))):
            os.makedirs(directory, exist_ok=True)
            with open(os.path.join(directory, f"{name}.{key}.json"), "w",
                      encoding="utf-8") as handle:
                json.dump({**header, key: data}, handle, indent=1, ensure_ascii=False)
                handle.write("\n")


if __name__ == "__main__":
    main()
