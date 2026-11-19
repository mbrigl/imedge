"""The figures of Q-1, and how the benchmark derives, attributes, compares, and reports them.

Everything here is pure: it reads samples the runner took and returns numbers and verdicts, so the
self-test `scripts/test-bench-baseline.sh` decides it without a node running.
"""

import json
import math

# The figures of Q-1, in its order. `spec` is the wording of SPECIFICATION.md, which the
# self-test matches against Q-1, so a figure added there and missing here fails it.
FIGURES = [
    {"key": "stored_measurements_per_s", "spec": "stored measurements per second per node",
     "unit": "1/s", "higher_is_better": True},
    {"key": "polled_targets_per_s", "spec": "polled targets per second",
     "unit": "1/s", "higher_is_better": True},
    {"key": "scenario_latency_p50_ms", "spec": "p50 and p99 scenario latency",
     "unit": "ms", "higher_is_better": False},
    {"key": "scenario_latency_p99_ms", "spec": "p50 and p99 scenario latency",
     "unit": "ms", "higher_is_better": False},
    {"key": "end_to_end_latency_p50_ms", "spec": "end-to-end latency to the central database",
     "unit": "ms", "higher_is_better": False},
    {"key": "end_to_end_latency_p99_ms", "spec": "end-to-end latency to the central database",
     "unit": "ms", "higher_is_better": False},
    {"key": "discovered_addresses_per_s", "spec": "discovered addresses per second",
     "unit": "1/s", "higher_is_better": True},
    {"key": "cpu_cores_per_1000_targets", "spec": "CPU and memory per 1,000 targets",
     "unit": "cores", "higher_is_better": False},
    {"key": "memory_mib_per_1000_targets", "spec": "CPU and memory per 1,000 targets",
     "unit": "MiB", "higher_is_better": False},
    {"key": "central_db_changes_per_s", "spec": "changes per second in the central database",
     "unit": "1/s", "higher_is_better": True},
]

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


def compare(first, second, tolerance=0.10):
    """Compares the figures of two reports. Returns a list of (key, first, second, deviation,
    within) with deviation relative to the first report's value."""
    rows = []
    for figure in FIGURES:
        key = figure["key"]
        a = first["figures"].get(key, {}).get("value")
        b = second["figures"].get(key, {}).get("value")
        if a is None or b is None:
            rows.append((key, a, b, None, False))
            continue
        if a == b:
            deviation = 0.0
        elif a == 0:
            deviation = math.inf
        else:
            deviation = abs(b - a) / abs(a)
        rows.append((key, a, b, deviation, deviation <= tolerance))
    return rows


def missing_figures(report):
    """The keys of Q-1 figures a report lacks a value or a limit for."""
    missing = []
    for figure in FIGURES:
        entry = report.get("figures", {}).get(figure["key"])
        if not entry or entry.get("value") is None or entry.get("limited_by") not in LIMITS:
            missing.append(figure["key"])
    return missing


def _fmt(value):
    if value is None:
        return "n/a"
    if isinstance(value, float):
        return f"{value:,.3f}" if abs(value) < 10 else f"{value:,.1f}"
    return f"{value:,}"


def render_markdown(report):
    """The report as Markdown, for a human to read beside the JSON."""
    lines = ["# Baseline of the PHP node", ""]
    hw = report.get("hardware", {})
    if "other_load_max_cores" in report:
        quiet = report["other_load_max_cores"]
    else:
        quiet = None
    lines.append(f"Measured {report.get('started', '')} on {hw.get('cpu', 'unknown CPU')}, "
                 f"{hw.get('cores', '?')} cores, {hw.get('memory_gib', '?')} GiB RAM, "
                 f"working directory on {hw.get('disk', 'unknown disk')}; kernel "
                 f"{hw.get('kernel', '?')}.")
    if quiet is not None:
        lines.append(f"Processes outside the benchmark used up to {quiet:.2f} cores during a "
                     "measured window.")
    lines.append("")
    lines += ["| Figure | Value | Unit | Limited by | Evidence |", "| --- | ---: | --- | --- | --- |"]
    for figure in FIGURES:
        entry = report.get("figures", {}).get(figure["key"], {})
        lines.append(f"| {figure['key']} | {_fmt(entry.get('value'))} | {figure['unit']} | "
                     f"{entry.get('limited_by', 'n/a')} | {entry.get('evidence', '')} |")
    lines += ["", "## Scenarios and their data", "", "| Scenario | Data |", "| --- | --- |"]
    for name, origin in sorted(report.get("scenario_origins", {}).items()):
        lines.append(f"| {name} | {origin} |")
    lines += ["", "## Steps of the ramp", "",
              "| Targets | Executions/s | Expected/s | Measurements/s | p50 ms | p99 ms | "
              "Failures | Saturated | Limited by |",
              "| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | --- |"]
    for step in report.get("steps", []):
        lines.append(
            f"| {step['targets']} | {_fmt(step['executions_per_s'])} | "
            f"{_fmt(step['expected_executions_per_s'])} | {_fmt(step['measurements_per_s'])} | "
            f"{_fmt(step['latency_p50_ms'])} | {_fmt(step['latency_p99_ms'])} | "
            f"{step['failures']} | {'yes' if step['saturated'] else 'no'} | "
            f"{step['limited_by']} |")
    lines += ["", "## Software", "", "```", json.dumps(report.get("software", {}), indent=2),
              "```", ""]
    for note in report.get("notes", []):
        lines.append(f"- {note}")
    return "\n".join(lines) + "\n"
