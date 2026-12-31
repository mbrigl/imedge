"""The figures of Q-1, and how the benchmark derives, attributes, compares, and reports them.

Everything here is pure: it reads samples the runner took and returns numbers and verdicts, so the
self-test `scripts/test-bench-baseline.sh` decides it without a node running.
"""

import json
import math

# The figures of Q-1, in its order. `spec` is the wording of SPECIFICATION.md, which the
# self-test matches against Q-1, so a figure added there and missing here fails it. A figure with
# `fixed_load` is taken at a load the settings fix, so two runs compare only at the same load. A
# figure with `informative` is reported and compared but does not decide criterion 2: the
# maintainer decided on 2026-11-21 that end-to-end latency, from 300 probes in whole
# milliseconds, spreads too widely between runs (p99 of 86 to 170 ms) to hold to 10 percent.
FIGURES = [
    {"key": "stored_measurements_per_s", "spec": "stored measurements per second per node",
     "unit": "1/s", "higher_is_better": True},
    {"key": "polled_targets_per_s", "spec": "polled targets per second",
     "unit": "1/s", "higher_is_better": True},
    {"key": "scenario_latency_p50_ms", "spec": "p50 and p99 scenario latency",
     "unit": "ms", "higher_is_better": False, "fixed_load": True},
    {"key": "scenario_latency_p99_ms", "spec": "p50 and p99 scenario latency",
     "unit": "ms", "higher_is_better": False, "fixed_load": True},
    {"key": "end_to_end_latency_p50_ms", "spec": "end-to-end latency to the central database",
     "unit": "ms", "higher_is_better": False, "fixed_load": True, "informative": True},
    {"key": "end_to_end_latency_p99_ms", "spec": "end-to-end latency to the central database",
     "unit": "ms", "higher_is_better": False, "fixed_load": True, "informative": True},
    {"key": "discovered_addresses_per_s", "spec": "discovered addresses per second",
     "unit": "1/s", "higher_is_better": True},
    {"key": "cpu_cores_per_1000_targets", "spec": "CPU and memory per 1,000 targets",
     "unit": "cores", "higher_is_better": False, "fixed_load": True},
    {"key": "memory_mib_per_1000_targets", "spec": "CPU and memory per 1,000 targets",
     "unit": "MiB", "higher_is_better": False, "fixed_load": True},
    {"key": "central_db_changes_per_s", "spec": "changes per second in the central database",
     "unit": "1/s", "higher_is_better": True},
]

# The figures of Q-1 the Rust node measures. It offers no discovery and no central database yet,
# and records no duration per execution, so the others stay without a value in its report.
RUST_NODE_MEASURED = ("stored_measurements_per_s", "polled_targets_per_s",
                      "cpu_cores_per_1000_targets", "memory_mib_per_1000_targets")

# What may limit a figure. The ticket names the first four; the last two say that none of them
# did: the node paced itself, or the ramp ended before the node saturated.
LIMITS = ("cpu", "disk", "network", "simulator", "node pacing", "not saturated")

# A step is saturated when the node completes fewer scenario executions than the schedule asks
# for, or when polls fail; the thresholds leave room for the jitter of a short window.
SATURATION_SHARE = 0.90
FAILURE_SHARE = 0.01

# A process counts as busy at this share of one core; PHP workers and snmpsim run one thread.
BUSY_CORE = 0.90
# The share of the machine's cores in use from which the machine counts as busy.
BUSY_MACHINE = 0.90
# The share of time some task waited for I/O (pressure stall information) that counts as disk-bound.
BUSY_DISK = 0.10

SAMPLE_ORIGIN = "simulated from sample data"

# The note an informative figure carries in a comparison and in a report.
INFORMATIVE_NOTE = ("informative: 300 probes in whole ms at 1,000 targets; p99 spread 86–170 ms "
                    "across the runs so far; not judged")

# The number of targets a step of the ramp rounds to.
STEP_GRAIN = 50

# The bounds of the hub's scale (Q-6), as the harness judges the metric store of an edge node: a
# node whose stored position lags more than HUB_LAG_AT_MOST_S behind the newest change it pushed
# does not hold the load, and the hub holds it only if, once the load stops, every node's lag
# falls to HUB_DRAINED_S or less within HUB_DRAIN_WITHIN_S.
HUB_LAG_AT_MOST_S = 10
HUB_DRAINED_S = 2
HUB_DRAIN_WITHIN_S = 60
# The load of Q-6 itself: at least this many nodes pushing this many changes per second in all
# for this long. A smaller load holds nothing about Q-6.
HUB_NODES_AT_LEAST = 100
HUB_RATE_AT_LEAST = 1000
HUB_SECONDS_AT_LEAST = 600


def _round(targets, grain):
    return max(grain, int(round(targets / grain)) * grain)


def _loads(results, index):
    """Each load of a capacity search with the outcomes of its measurements for polling (index
    1) or storing (index 2)."""
    loads = {}
    for result in results:
        loads.setdefault(result[0], []).append(result[index])
    return loads


def _failing(loads):
    """The loads no measurement sustained; one with a single measurement is not yet
    confirmed."""
    return sorted(t for t, outcomes in loads.items() if not any(outcomes))


def next_step(fixed, results, factor, resolution, maximum, grain=STEP_GRAIN):
    """The next number of targets of the capacity search, or None when it is done.

    `results` holds (targets, polling_ok, storing_ok) of the steps measured so far, a load
    measured twice appearing twice; storing is ok only where polling is. The search runs the
    fixed steps, then grows by `factor` until polling fails or `maximum` is reached, then bisects
    each bracket of a last sustained and a first failed load, polling's first, until the failed
    load is at most `resolution` above the sustained one. The first failed load of a bracket is
    measured a second time before it counts: a load fails only when both measurements failed,
    so one flaky step does not set a capacity. A failed step past the collapse never enters a
    figure, and two runs of the same capacity report loads at most `resolution` apart."""
    done = {t for t, _, _ in results}
    for index in (1, 2):
        loads = _loads(results, index)
        failing = _failing(loads)
        if failing and len(loads[failing[0]]) < 2:
            return failing[0]
    polling_failed = _failing(_loads(results, 1))
    for targets in fixed:
        if targets not in done:
            return None if polling_failed else targets
    if not polling_failed:
        top = max(done)
        grown = max(top + grain, _round(top * factor, grain))
        if grown <= maximum:
            return grown
    for index in (1, 2):
        low, high = bracket(results, index)
        if low is None or high is None or high <= low * (1 + resolution):
            continue
        middle = _round((low * high) ** 0.5, grain)
        if low < middle < high and middle not in done:
            return middle
    return None


def confirmed_failure(results, index):
    """The lowest load whose every measurement failed, at least two of them; None without
    one."""
    loads = _loads(results, index)
    confirmed = [t for t in _failing(loads) if len(loads[t]) >= 2]
    return confirmed[0] if confirmed else None


def bracket(results, index):
    """(last sustained load, first failed load) of a capacity search for polling (index 1) or
    storing (index 2); either is None when the search found none. A load that any measurement
    sustained counts as sustained."""
    loads = _loads(results, index)
    failing = _failing(loads)
    high = failing[0] if failing else None
    below = [t for t, outcomes in loads.items() if any(outcomes) and (high is None or t < high)]
    return (max(below) if below else None), high


def foreign_cores(first, last, seconds, tick):
    """The cores processes outside the benchmark used between two snapshots of every process.

    A snapshot maps (pid, start time) to `ticks` (its own user and system time), `children` (the
    time of children it reaped), `ours` (part of the benchmark's process tree), and `kernel` (a
    kernel thread). A process of the benchmark or a kernel thread counts for nothing. A process
    that started between the snapshots counts with all its time. The kernel's work that /proc
    charges to no process, such as the loopback traffic of the simulator, is not in any process
    and so not in this figure."""
    total = 0
    for key, now in last.items():
        before = first.get(key)
        if now["ours"] or now["kernel"] or (before is not None and before["ours"]):
            continue
        if before is None:
            total += now["ticks"] + now["children"]
        else:
            total += (now["ticks"] - before["ticks"]) + (now["children"] - before["children"])
    return max(0.0, total / tick / seconds) if seconds else 0.0


def same_boot(first, second):
    """Whether two reports were measured on one boot of the same kernel: (same, why)."""
    a, b = first.get("hardware", {}), second.get("hardware", {})
    if not a.get("boot_id") or not b.get("boot_id"):
        return False, "a report does not record the boot it ran on"
    if a["boot_id"] != b["boot_id"]:
        return False, (f"the runs ran on different boots ({a['boot_id']}, kernel "
                       f"{a.get('kernel', '?')}; {b['boot_id']}, kernel {b.get('kernel', '?')})")
    return True, f"both runs ran on boot {a['boot_id']}, kernel {a.get('kernel', '?')}"


def percentile(values, share):
    """The nearest-rank percentile of values; None for none."""
    if not values:
        return None
    ordered = sorted(values)
    rank = max(1, math.ceil(share * len(ordered)))
    return ordered[rank - 1]


def expected_executions_per_s(targets, intervals):
    """Scenario executions per second the schedule asks for: each target runs each scenario
    once per its interval."""
    return targets * sum(1.0 / interval for interval in intervals)


def is_saturated(step):
    """Whether polling saturated in a measured step: the node completed fewer scenario
    executions than the schedule asks for, or polls failed. `step` carries `executions_per_s`,
    `expected_executions_per_s`, `failures`, and `executions`."""
    expected = step["expected_executions_per_s"]
    if expected and step["executions_per_s"] < SATURATION_SHARE * expected:
        return True
    attempts = step["executions"] + step["failures"]
    return bool(attempts) and step["failures"] > FAILURE_SHARE * attempts


def measurements_saturated(step, per_target):
    """Whether the measurement path saturated: rrdcached received fewer updates per target than
    at the first step of the ramp, `per_target` updates per second and target."""
    expected = per_target * step["targets"]
    return bool(expected) and step["measurements_per_s"] < SATURATION_SHARE * expected


def limiting_resource(usage):
    """The resource that limited a saturated measurement, from its resource usage.

    `usage` holds:
      - `simulator_busiest_core`: the highest share of one core a simulator process used;
      - `simulator_udp_drops`: datagrams the kernel dropped at the simulator's sockets;
      - `io_pressure`: the share of time some task stalled on I/O;
      - `node_busiest_core`: the same for the node's processes, `node_busiest_process` its name;
      - `node_udp_drops`: datagrams dropped at the node's sockets, which it did not read in time;
      - `machine_busy`: the share of all cores in use;
      - `udp_drops`: datagrams dropped at sockets of neither;
      - `paced`: the node itself held the rate (a fixed send rate), or absent.
    Returns (limit, evidence). The simulator wins over the node: a node that waits for a
    saturated simulator also slows down. A datagram dropped on loopback means its reader was
    too slow, so drops at a socket count for the process that owns it.
    """
    if usage.get("simulator_busiest_core", 0.0) >= BUSY_CORE:
        return "simulator", (
            f"a simulator process used {usage['simulator_busiest_core']:.0%} of a core")
    if usage.get("simulator_udp_drops", 0) > 0:
        return "simulator", (
            f"the simulator's sockets dropped {usage['simulator_udp_drops']} datagrams")
    if usage.get("io_pressure", 0.0) >= BUSY_DISK:
        return "disk", f"tasks stalled on I/O {usage['io_pressure']:.0%} of the time"
    if usage.get("node_busiest_core", 0.0) >= BUSY_CORE:
        return "cpu", (
            f"{usage.get('node_busiest_process', 'a node process')} used "
            f"{usage['node_busiest_core']:.0%} of a core")
    if usage.get("node_udp_drops", 0) > 0:
        return "cpu", (
            f"the node's sockets dropped {usage['node_udp_drops']} datagrams it did not read "
            f"in time; its busiest process, {usage.get('node_busiest_process')}, used "
            f"{usage.get('node_busiest_core', 0.0):.0%} of a core")
    if usage.get("machine_busy", 0.0) >= BUSY_MACHINE:
        return "cpu", f"the machine's cores were {usage['machine_busy']:.0%} busy"
    if usage.get("udp_drops", 0) > 0:
        return "network", f"the kernel dropped {usage['udp_drops']} UDP datagrams"
    if usage.get("paced"):
        return "node pacing", usage["paced"]
    return "not saturated", "no resource reached its threshold"


def scenario_origins(scenarios, walk_oids=None, walk_name=None):
    """Where the data of each scenario comes from.

    `scenarios` maps a scenario name to the object identifiers it reads. Without a recorded walk
    every scenario is simulated from sample data. With one, a scenario whose identifiers the walk
    answers is marked by the walk's name; one it does not answer is marked as not covered.
    """
    origins = {}
    for name, oids in sorted(scenarios.items()):
        if walk_oids is None:
            origins[name] = SAMPLE_ORIGIN
        elif any(_covers(walk_oids, oid) for oid in oids):
            origins[name] = f"recorded walk {walk_name}"
        else:
            origins[name] = "not covered by the recorded walk"
    return origins


def _covers(walk_oids, oid):
    prefix = oid + "."
    return any(w == oid or w.startswith(prefix) for w in walk_oids)


def measured(report):
    """The keys of the figures a report measured: those it lists, those of the Rust node for a
    report of it that lists none, as the reports before 2026-12-31 do, or None for every figure."""
    if report.get("measured") is not None:
        return report["measured"]
    if report.get("node") == "rust":
        return list(RUST_NODE_MEASURED)
    return None


def judged_figures(first, second):
    """The figures of Q-1 that both reports measured, in the order of Q-1."""
    keys = [measured(first), measured(second)]
    return [f for f in FIGURES if all(k is None or f["key"] in k for k in keys)]


def not_measured(first, second):
    """The keys of the figures of Q-1 that one of two reports did not measure."""
    judged = {f["key"] for f in judged_figures(first, second)}
    return [f["key"] for f in FIGURES if f["key"] not in judged]


def _pairs(first, second):
    """The figures both reports measured, each as (figure, first value, second value, change,
    problem, note). `change` is signed and relative to the first value, None when a value is
    missing. `problem` says why the pair cannot be judged: a missing value, or a figure of a
    fixed load taken at different loads; else None. `note` joins the problem, a lower bound, and
    the note of an informative figure."""
    pairs = []
    for figure in judged_figures(first, second):
        key = figure["key"]
        entry_a, entry_b = first["figures"].get(key, {}), second["figures"].get(key, {})
        a, b = entry_a.get("value"), entry_b.get("value")
        load_a, load_b = entry_a.get("targets"), entry_b.get("targets")
        problem, change = None, None
        if a is None or b is None:
            problem = "a value is missing"
        else:
            if figure.get("fixed_load") and load_a is not None and load_b is not None \
                    and load_a != load_b:
                problem = f"taken at different loads: {load_a} and {load_b} targets"
            if a == b:
                change = 0.0
            elif a == 0:
                change = math.copysign(math.inf, b - a)
            else:
                change = (b - a) / abs(a)
        parts = [problem] if problem else []
        bounds = sorted({e["bound"] for e in (entry_a, entry_b) if e.get("bound")})
        if bounds:
            parts.append(f"lower bound ({', '.join(bounds)})")
        if figure.get("informative"):
            parts.append(INFORMATIVE_NOTE)
        pairs.append((figure, a, b, change, problem, "; ".join(parts)))
    return pairs


def compare(first, second, tolerance=0.10):
    """Compares the figures of two reports. Returns a list of (key, first, second, deviation,
    within, note) with deviation relative to the first report's value. A figure of a fixed load
    that the two runs took at different loads is not within, whatever its deviation. A figure
    that either report did not measure has no row."""
    rows = []
    for figure, a, b, change, problem, note in _pairs(first, second):
        deviation = None if change is None else abs(change)
        within = problem is None and deviation <= tolerance
        rows.append((figure["key"], a, b, deviation, within, note))
    return rows


def compare_builds(base, new, tolerance=0.10):
    """Compares two builds of one node, apart from criterion 2: each figure is judged only in
    the direction that is worse. Returns a list of (key, base, new, change, judged, note), with
    change signed and relative to the base's value. `judged` is "worse" beyond the tolerance in
    the direction that is worse, "better" beyond it in the other, "within", "not comparable" for
    a missing value or a figure of a fixed load taken at another load, or "informative" for an
    informative figure, which is never judged. "worse" and "not comparable" fail the comparison;
    "better" is reported and never fails."""
    rows = []
    for figure, a, b, change, problem, note in _pairs(base, new):
        if figure.get("informative"):
            judged = "informative"
        elif problem:
            judged = "not comparable"
        else:
            worse = -change if figure["higher_is_better"] else change
            judged = ("worse" if worse > tolerance else "better" if -worse > tolerance
                      else "within")
        rows.append((figure["key"], a, b, change, judged, note))
    return rows


BUILDS_FAIL = ("worse", "not comparable")


def undecided(first, second, quiet_cores, tolerance=None):
    """Why two reports decide nothing: runs of different boots, an aborted report, which is never
    judged, a run that processes outside the benchmark disturbed, or a capacity search that ended
    with a bracket wider than the tolerance, such as one that failed at a fixed step. Reports of
    two kinds of node, or that measured other figures, decide nothing either: a comparison of the
    figures they share alone would pass on what one never measured. Empty when they decide."""
    reasons = []
    same, why = same_boot(first, second)
    if not same:
        reasons.append(why)
    kinds = [report.get("node", "php") for report in (first, second)]
    if kinds[0] != kinds[1]:
        reasons.append(f"the runs are of two kinds of node, {kinds[0]} and {kinds[1]}")
    every = {f["key"] for f in FIGURES}
    keys = [every if measured(r) is None else set(measured(r)) for r in (first, second)]
    if keys[0] != keys[1]:
        reasons.append(f"the second run measured other figures than the first: "
                       f"{', '.join(sorted(keys[0] ^ keys[1]))}")
    if not judged_figures(first, second):
        reasons.append("the runs share no figure to judge")
    for name, report in (("the first run", first), ("the second run", second)):
        if report.get("aborted"):
            reasons.append(f"{name} aborted: {report['aborted']}")
    for name, report in (("the first run", first), ("the second run", second)):
        other = report.get("other_load_max_cores")
        if other is None or other > quiet_cores:
            shown = "unknown" if other is None else f"{other:.2f}"
            reasons.append(f"{name} was not quiet ({shown} cores of other load, more than "
                           f"{quiet_cores})")
    tolerance = tolerance if tolerance is not None else 0.10
    for name, report in (("the first run", first), ("the second run", second)):
        for key, share in sorted((report.get("resolution") or {}).items()):
            if share is not None and share > tolerance:
                reasons.append(f"{name} bracketed {key} only to {share:.0%}, wider than the "
                               f"tolerance of {tolerance:.0%}")
    return reasons


def verdict(first, second, rows, quiet_cores, tolerance=None):
    """Whether two reports decide criterion 2: (decided, met, reasons). Runs of different boots,
    an aborted report, which is never judged, a run that processes outside the benchmark
    disturbed, or a capacity search that ended with a bracket wider than the tolerance, such as
    one that failed at a fixed step, do not decide it (`undecided`). `met` covers the decisive
    figures only; an informative figure is compared but not judged."""
    reasons = undecided(first, second, quiet_cores, tolerance)
    met = all(row[4] for row in rows if not is_informative(row[0]))
    return not reasons, met, reasons


def is_informative(key):
    """Whether a figure is reported for reference only and does not decide criterion 2."""
    return any(f["key"] == key and f.get("informative") for f in FIGURES)


def missing_figures(report):
    """The keys of Q-1 figures a report lacks a value or a limit for; of a report that measured
    only some (`measured`), such as one of the Rust node, of the ingest alone, or of the Rust hub,
    among those."""
    missing = []
    keys = measured(report)
    for figure in FIGURES:
        if keys is not None and figure["key"] not in keys:
            continue
        entry = report.get("figures", {}).get(figure["key"])
        if not entry or entry.get("value") is None or entry.get("limited_by") not in LIMITS:
            missing.append(figure["key"])
    return missing


def hub_scale(load):
    """Whether the hub held the load of Q-6, from the report of its change sources: (held,
    evidence) as a dict. It holds when no node's lag exceeded HUB_LAG_AT_MOST_S while the load
    ran, every node's lag fell to HUB_DRAINED_S or less within HUB_DRAIN_WITHIN_S of its end, and
    the hub confirms each node's position as the newest change the node pushed. It holds only for
    the load of Q-6: at least HUB_NODES_AT_LEAST nodes, which pushed HUB_RATE_AT_LEAST changes
    per second over at least HUB_SECONDS_AT_LEAST."""
    reasons = []
    nodes, pushed, seconds = load.get("nodes"), load.get("pushed"), load.get("seconds")
    if nodes is None or nodes < HUB_NODES_AT_LEAST:
        reasons.append(f"the load had {_fmt(nodes)} nodes, fewer than {HUB_NODES_AT_LEAST}")
    if seconds is None or seconds < HUB_SECONDS_AT_LEAST:
        reasons.append(f"the load ran {_fmt(seconds)} s, less than {HUB_SECONDS_AT_LEAST} s")
    if pushed is None or pushed < HUB_RATE_AT_LEAST * HUB_SECONDS_AT_LEAST:
        reasons.append(f"the load pushed {_fmt(pushed)} changes, fewer than "
                       f"{HUB_RATE_AT_LEAST:,} changes/s over {HUB_SECONDS_AT_LEAST} s")
    lag, drain = load.get("lag_max_s"), load.get("drain_s")
    if lag is None or lag > HUB_LAG_AT_MOST_S:
        reasons.append(f"a node lagged {_fmt(lag)} s, more than {HUB_LAG_AT_MOST_S} s "
                       f"({load.get('lag_max_node')})")
    if drain is None or drain > HUB_DRAIN_WITHIN_S:
        reasons.append(f"the lag fell to {HUB_DRAINED_S} s or less only after {_fmt(drain)} s, "
                       f"not within {HUB_DRAIN_WITHIN_S} s")
    unconfirmed = load.get("unconfirmed")
    if unconfirmed is None or unconfirmed:
        reasons.append(f"the hub does not confirm the newest position of "
                       f"{'every node' if unconfirmed is None else len(unconfirmed)} nodes")
    measured = (f"{load.get('nodes')} nodes pushed {load.get('pushed')} changes in "
                f"{_fmt(load.get('seconds'))} s at {_fmt(load.get('rate'))} changes/s; the "
                f"highest lag {_fmt(lag)} s, drained to {HUB_DRAINED_S} s in {_fmt(drain)} s")
    return {"held": not reasons, "lag_max_s": lag, "drain_s": drain,
            "evidence": "; ".join([measured, *reasons])}


def _fmt(value):
    if value is None:
        return "n/a"
    if isinstance(value, float):
        return f"{value:,.3f}" if abs(value) < 10 else f"{value:,.1f}"
    return f"{value:,}"


def _files(step):
    if "files_complete" not in step:
        return "n/a"
    return "all created" if step["files_complete"] else "INCOMPLETE"


def render_markdown(report):
    """The report as Markdown, for a human to read beside the JSON."""
    title = {"rust": "The Rust node under the load of the baseline",
             "hub": "The Rust hub under the backlog of the baseline"}.get(
        report.get("node"), "Baseline of the PHP node")
    lines = [f"# {title}", ""]
    hw = report.get("hardware", {})
    if "other_load_max_cores" in report:
        quiet = report["other_load_max_cores"]
    else:
        quiet = None
    if report.get("aborted"):
        lines += [f"**ABORTED: {report['aborted']}.** The report holds the steps measured "
                  "before.", ""]
    lines.append(f"Measured {report.get('started', '')} on {hw.get('cpu', 'unknown CPU')}, "
                 f"{hw.get('cores', '?')} cores, {hw.get('memory_gib', '?')} GiB RAM, "
                 f"working directory on {hw.get('disk', 'unknown disk')}; kernel "
                 f"{hw.get('kernel', '?')}, boot {hw.get('boot_id', '?')}.")
    if quiet is not None:
        lines.append(f"Processes outside the benchmark's process tree used up to {quiet:.2f} "
                     "cores during a measured window.")
    lines.append("")
    lines += ["| Figure | Value | Unit | Limited by | Evidence |", "| --- | ---: | --- | --- | --- |"]
    for figure in FIGURES:
        entry = report.get("figures", {}).get(figure["key"], {})
        evidence = entry.get("evidence", "")
        if figure.get("informative"):
            evidence = f"{INFORMATIVE_NOTE}; {evidence}" if evidence else INFORMATIVE_NOTE
        lines.append(f"| {figure['key']} | {_fmt(entry.get('value'))} | {figure['unit']} | "
                     f"{entry.get('limited_by', 'n/a')} | {evidence} |")
    rate = report.get("informational", {}).get("rrd_files_created_per_s")
    if rate is not None:
        warmup = report.get("warmup", {})
        lines += ["", f"Informational, not a figure of Q-1: the node created {rate:,.1f} RRD files "
                  f"per second during the warm-up, {warmup.get('files_per_target')} per target "
                  f"of {warmup.get('file_mib', 0):.1f} MiB each; "
                  f"{warmup.get('incomplete', 0)} targets ended without all their files."]
    if report.get("node") == "hub":
        writer = (report.get("settings") or {}).get("writer") or {}
        scale = report.get("scale") or {}
        if writer.get("store") == "mysql":
            shown = ("MySQL mode, innodb_flush_log_at_trx_commit="
                     f"{writer.get('innodb_flush_log_at_trx_commit')} sync_binlog="
                     f"{writer.get('sync_binlog')} log_bin={writer.get('log_bin')}")
        else:
            shown = (f"journal_mode={writer.get('journal_mode')} "
                     f"synchronous={writer.get('synchronous')}")
        lines += ["", f"The hub's writing connection: {shown}.", "",
                  f"Scale of Q-6: {'held' if scale.get('held') else 'NOT held'}; "
                  f"{scale.get('evidence')}."]
    shares = report.get("resolution") or {}
    shown = ", ".join(f"{key} {share:.1%}" for key, share in sorted(shares.items())
                      if share is not None)
    if shown:
        lines += ["", f"Resolution of the capacity search: {shown} (the first failed load lies "
                  "that far above the reported one)."]
    if report.get("node") == "hub":
        # The hub runs no scenarios and no ramp.
        return _tail(lines, report)
    lines += ["", "## Scenarios and their data", "", "| Scenario | Data |", "| --- | --- |"]
    for name, origin in sorted(report.get("scenario_origins", {}).items()):
        lines.append(f"| {name} | {origin} |")
    lines += ["", "## Steps of the ramp", "",
              "| Targets | Executions/s | Expected/s | Measurements/s | p50 ms | p99 ms | "
              "Failures | RRD files | Saturated | Limited by |",
              "| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- | --- |"]
    for step in sorted(report.get("steps", []), key=lambda s: s["targets"]):
        lines.append(
            f"| {step['targets']} | {_fmt(step['executions_per_s'])} | "
            f"{_fmt(step['expected_executions_per_s'])} | {_fmt(step['measurements_per_s'])} | "
            f"{_fmt(step['latency_p50_ms'])} | {_fmt(step['latency_p99_ms'])} | "
            f"{step['failures']} | {_files(step)} | {'yes' if step['saturated'] else 'no'} | "
            f"{step['limited_by']} |")
    return _tail(lines, report)


def _tail(lines, report):
    """The software and the notes after the lines of a report, as one text."""
    lines += ["", "## Software", "", "```", json.dumps(report.get("software", {}), indent=2),
              "```", ""]
    for note in report.get("notes", []):
        lines.append(f"- {note}")
    return "\n".join(lines) + "\n"
