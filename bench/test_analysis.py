"""Self-test of the benchmark's analysis: the figures it reports, how it compares two runs, what it
names as the limit, and how it marks simulated scenarios. Run by scripts/test-bench-baseline.sh.

Verifies: Q-1
"""

import contextlib
import getpass
import io
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import analysis  # noqa: E402
import baseline  # noqa: E402
import sampledata  # noqa: E402

REPO = os.path.dirname(HERE)


def q1_parts():
    """The decisive figures Q-1 lists after the last colon of its first sentence, and the
    informative ones it names in the sentence "<figure> is reported as an informative figure"."""
    with open(os.path.join(REPO, "docs", "SPECIFICATION.md"), encoding="utf-8") as handle:
        text = handle.read()
    item = re.search(r"\*\*Q-1\*\*(.*?)(?=\n- \*\*Q-2\*\*)", text, re.S).group(1)
    flat = " ".join(item.split())
    listed = flat.split(". ", 1)[0].rsplit(":", 1)[1].rstrip(".")
    parts = re.split(r",\s+(?:and\s+)?", listed)
    decisive = [p.strip() for p in parts if p.strip()]
    informative = [m[0].lower() + m[1:] for m in
                   re.findall(r"(?:^|\. )([^.]*?) is reported as an informative figure", flat)]
    return decisive, informative


def q1_items():
    decisive, informative = q1_parts()
    return decisive + informative


def full_report(value=1.0, limit="cpu"):
    return {"figures": {f["key"]: {"value": value, "limited_by": limit, "evidence": "e"}
                        for f in analysis.FIGURES}}


class FiguresOfQ1(unittest.TestCase):
    """Criterion 1: the report carries every figure Q-1 lists."""

    def test_every_figure_of_q1_has_a_key(self):
        items = q1_items()
        self.assertGreaterEqual(len(items), 7)
        specs = {f["spec"] for f in analysis.FIGURES}
        self.assertEqual(set(items), specs)

    def test_the_informative_figures_of_q1_are_informative_in_the_report(self):
        _, informative = q1_parts()
        self.assertTrue(informative)
        marked = {f["spec"] for f in analysis.FIGURES if analysis.is_informative(f["key"])}
        self.assertEqual(set(informative), marked)

    def test_a_report_without_a_figure_is_incomplete(self):
        report = full_report()
        self.assertEqual(analysis.missing_figures(report), [])
        del report["figures"]["central_db_changes_per_s"]
        report["figures"]["polled_targets_per_s"]["value"] = None
        self.assertEqual(analysis.missing_figures(report),
                         ["polled_targets_per_s", "central_db_changes_per_s"])

    def test_the_markdown_names_every_figure(self):
        text = analysis.render_markdown(full_report())
        for figure in analysis.FIGURES:
            self.assertIn(figure["key"], text)


class TwoRuns(unittest.TestCase):
    """Criterion 2: two runs compare figure by figure against a tolerance of 10 percent."""

    def test_within_and_beyond_the_tolerance(self):
        first, second = full_report(100.0), full_report(109.0)
        self.assertTrue(all(row[4] for row in analysis.compare(first, second)))
        second["figures"]["polled_targets_per_s"]["value"] = 111.0
        rows = {row[0]: row for row in analysis.compare(first, second)}
        self.assertFalse(rows["polled_targets_per_s"][4])
        self.assertAlmostEqual(rows["polled_targets_per_s"][3], 0.11)

    def test_a_missing_figure_fails_the_comparison(self):
        second = full_report()
        second["figures"]["discovered_addresses_per_s"]["value"] = None
        rows = {row[0]: row for row in analysis.compare(full_report(), second)}
        self.assertFalse(rows["discovered_addresses_per_s"][4])

    def test_a_figure_of_a_fixed_load_compares_only_at_the_same_load(self):
        first, second = full_report(100.0), full_report(100.0)
        first["figures"]["scenario_latency_p50_ms"]["targets"] = 1000
        second["figures"]["scenario_latency_p50_ms"]["targets"] = 500
        for report, load in ((first, 6850), (second, 7050)):
            report["figures"]["polled_targets_per_s"]["targets"] = load
            report["figures"]["stored_measurements_per_s"]["targets"] = load
        rows = {row[0]: row for row in analysis.compare(first, second)}
        self.assertFalse(rows["scenario_latency_p50_ms"][4])
        self.assertIn("different loads", rows["scenario_latency_p50_ms"][5])
        # The capacities: their load is the result, not a setting.
        self.assertTrue(rows["polled_targets_per_s"][4])
        self.assertTrue(rows["stored_measurements_per_s"][4])


class OneBoot(unittest.TestCase):
    """Criterion 2 is decided only by quiet runs on one boot of the host."""

    def report(self, boot, kernel="7.3.4", other=0.1):
        report = full_report()
        report["hardware"] = {"boot_id": boot, "kernel": kernel}
        report["other_load_max_cores"] = other
        return report

    def test_same_and_different_boots(self):
        self.assertTrue(analysis.same_boot(self.report("a"), self.report("a"))[0])
        same, why = analysis.same_boot(self.report("a", "7.3.3"), self.report("b"))
        self.assertFalse(same)
        self.assertIn("7.3.3", why)

    def test_a_report_without_its_boot_does_not_compare(self):
        self.assertFalse(analysis.same_boot(full_report(), self.report("a"))[0])

    def test_the_markdown_names_the_boot(self):
        self.assertIn("boot a.", analysis.render_markdown(self.report("a")))

    def verdict(self, first, second):
        rows = analysis.compare(first, second)
        return analysis.verdict(first, second, rows, baseline.QUIET_CORES)

    def test_quiet_runs_of_one_boot_decide(self):
        self.assertEqual(self.verdict(self.report("a"), self.report("a"))[:2], (True, True))

    def test_a_disturbed_run_does_not_decide(self):
        decided, met, reasons = self.verdict(self.report("a"), self.report("a", other=2.0))
        self.assertFalse(decided)
        self.assertTrue(met)
        self.assertIn("not quiet", reasons[0])

    def test_runs_of_two_boots_do_not_decide(self):
        self.assertFalse(self.verdict(self.report("a"), self.report("b"))[0])

    def test_an_informative_figure_beyond_the_tolerance_does_not_fail_the_verdict(self):
        first, second = self.report("a"), self.report("a")
        second["figures"]["end_to_end_latency_p99_ms"]["value"] = 1.5
        second["figures"]["end_to_end_latency_p50_ms"]["value"] = 1.2
        self.assertEqual(self.verdict(first, second)[:2], (True, True))
        self.assertTrue(analysis.is_informative("end_to_end_latency_p99_ms"))

    def test_a_decisive_figure_beyond_the_tolerance_still_fails_it(self):
        first, second = self.report("a"), self.report("a")
        second["figures"]["end_to_end_latency_p99_ms"]["value"] = 1.5
        second["figures"]["scenario_latency_p99_ms"]["value"] = 1.2
        self.assertEqual(self.verdict(first, second)[:2], (True, False))
        self.assertFalse(analysis.is_informative("scenario_latency_p99_ms"))

    def test_an_informative_row_carries_its_spread_note(self):
        rows = {row[0]: row for row in analysis.compare(full_report(100.0), full_report(150.0))}
        self.assertEqual(rows["end_to_end_latency_p99_ms"][5], analysis.INFORMATIVE_NOTE)
        self.assertEqual(rows["scenario_latency_p99_ms"][5], "")
        with tempfile.TemporaryDirectory() as work:
            paths = []
            for name, value in (("a", 100.0), ("b", 150.0)):
                report = dict(self.report("a"), figures=full_report(value)["figures"])
                paths.append(os.path.join(work, f"{name}.json"))
                with open(paths[-1], "w", encoding="utf-8") as handle:
                    json.dump(report, handle)
            out = os.path.join(work, "compare.md")
            with contextlib.redirect_stdout(io.StringIO()):
                baseline.compare_reports(paths[0], paths[1], 0.10, markdown=out)
            with open(out, encoding="utf-8") as handle:
                text = handle.read()
        self.assertIn(f"| 50.0% | informative | {analysis.INFORMATIVE_NOTE} |", text)
        self.assertIn("| scenario_latency_p99_ms | 100.0 | 150.0 | 50.0% | NO |  |", text)

    def test_the_report_notes_the_spread_of_an_informative_figure(self):
        text = analysis.render_markdown(full_report())
        line = next(l for l in text.splitlines() if l.startswith("| end_to_end_latency_p50_ms"))
        self.assertIn(analysis.INFORMATIVE_NOTE, line)
        line = next(l for l in text.splitlines() if l.startswith("| scenario_latency_p50_ms"))
        self.assertNotIn("informative", line)

    def test_a_coarse_bracket_does_not_decide(self):
        first, second = self.report("a"), self.report("a")
        second["resolution"] = {"polled_targets_per_s": 1.0, "stored_measurements_per_s": 0.02}
        decided, _, reasons = self.verdict(first, second)
        self.assertFalse(decided)
        self.assertIn("polled_targets_per_s only to 100%", reasons[0])

    def test_a_run_without_its_foreign_load_does_not_decide(self):
        second = self.report("a")
        del second["other_load_max_cores"]
        self.assertFalse(self.verdict(self.report("a"), second)[0])


FIXED = [250, 500, 1000, 2000]


def search(polls, stores, factor=1.25, resolution=0.03, maximum=12000, flaky=()):
    """The loads the capacity search probes on a node that sustains polling up to `polls`
    targets and storing up to `stores`, and fails the first measurement of a load in `flaky`."""
    results = []
    while True:
        targets = analysis.next_step(FIXED, results, factor, resolution, maximum)
        if targets is None:
            return results
        polling = targets <= polls
        if targets in flaky and targets not in [r[0] for r in results]:
            polling = False
        results.append((targets, polling, polling and targets <= stores))
        if len(results) > 40:
            raise AssertionError(f"the search does not end: {results}")


class CapacitySearch(unittest.TestCase):
    """Capacity below the collapse point: a coarse ramp, then bisection to the resolution."""

    def test_the_search_brackets_the_capacity_to_the_resolution(self):
        for polls in (2200, 4321, 7777, 8000, 11000):
            results = search(polls, 10**9)
            low, high = analysis.bracket(results, 1)
            self.assertLessEqual(low, polls)
            self.assertGreater(high, polls)
            self.assertLessEqual(high / low, 1.03 + analysis.STEP_GRAIN / low)
            # Every step past the collapse is a single failed one: the coarse step, then the
            # bisection's.
            self.assertLess(len(results), 20)

    def test_storing_has_a_bracket_of_its_own(self):
        results = search(8000, 5000)
        self.assertLessEqual(analysis.bracket(results, 2)[0], 5000)
        low, high = analysis.bracket(results, 2)
        self.assertLessEqual(high / low, 1.03 + analysis.STEP_GRAIN / low)

    def test_a_node_that_sustains_everything_ends_at_the_maximum(self):
        results = search(10**9, 10**9, maximum=6000)
        self.assertEqual(analysis.bracket(results, 1), (max(r[0] for r in results), None))
        self.assertLessEqual(max(r[0] for r in results), 6000)

    def test_the_first_failed_load_is_measured_twice(self):
        results = search(7777, 10**9)
        loads = [r[0] for r in results]
        low, high = analysis.bracket(results, 1)
        self.assertEqual(loads.count(high), 2)

    def test_one_flaky_step_does_not_set_the_capacity(self):
        steady = analysis.bracket(search(7777, 10**9), 1)[0]
        # 3900 is a step of the coarse ramp; one failed measurement of it is repeated.
        self.assertIn(3900, [r[0] for r in search(7777, 10**9)])
        flaky = search(7777, 10**9, flaky=(3900,))
        self.assertEqual(analysis.bracket(flaky, 1)[0], steady)

    def test_a_collapse_in_the_fixed_steps_stops_the_search(self):
        results = search(400, 400)
        self.assertEqual([r[0] for r in results][:2], [250, 500])
        self.assertEqual(analysis.bracket(results, 1), (250, 500))

    def test_two_nodes_of_almost_the_same_capacity_report_within_the_tolerance(self):
        for polls in range(2100, 11000, 37):
            first = analysis.bracket(search(polls, 10**9), 1)[0]
            second = analysis.bracket(search(int(polls * 1.02), 10**9), 1)[0]
            self.assertLessEqual(abs(second - first) / first, 0.10, polls)


def step(targets, polling=True, storing=True, complete=True, rate=None):
    expected = targets * 0.226
    stored_ok = polling and storing and complete
    return {"targets": targets, "executions_per_s": expected if polling else (rate or 0.0),
            "expected_executions_per_s": expected, "failures": 0, "executions": 1,
            "measurements_per_s": targets * 0.81 if stored_ok else targets * 0.5,
            "latency_p50_ms": 40.0, "latency_p99_ms": 130.0, "e2e_p50_ms": 15.0,
            "e2e_p99_ms": 90.0, "node_cores": 0.5 * targets / 1000,
            "node_memory_mib": 0.42 * targets, "files_complete": complete,
            "stream_lag_s": 0.0 if stored_ok else 30.0,
            "polling_saturated": not polling, "measurements_saturated": not stored_ok,
            "saturated": not (polling and stored_ok),
            "limited_by": ("cpu" if not polling else "disk") if not stored_ok else "not saturated",
            "limit_evidence": f"evidence of {targets}"}


DISCOVERY = {"addresses_per_s": 2660.0, "limited_by": "node pacing", "evidence": "e",
             "job": {}, "responders": 254}
INGEST = {"changes_per_s": 20000.0, "limited_by": "not saturated", "evidence": "e"}


def figures(steps):
    return baseline.build_figures(steps, DISCOVERY, INGEST, 1000)


def measured(polls, stores, collapsed_rate=0.0, incomplete=()):
    return [step(t, polling=p, storing=t <= stores, complete=t not in incomplete,
                 rate=collapsed_rate) for t, p, _ in search(polls, stores)]


class Capacity(unittest.TestCase):
    """Both capacities come from the highest sustained step, their limits from the step that
    failed above it."""

    def test_polled_targets_does_not_depend_on_the_collapsed_step(self):
        quiet, partial = figures(measured(7777, 10**9)), figures(
            measured(7777, 10**9, collapsed_rate=1500.0))
        for result in (quiet, partial):
            entry = result["polled_targets_per_s"]
            self.assertLessEqual(entry["targets"], 7777)
            self.assertEqual(entry["limited_by"], "cpu")
        self.assertEqual(quiet["polled_targets_per_s"]["value"],
                         partial["polled_targets_per_s"]["value"])

    def test_stored_measurements_is_a_capacity_with_its_own_limit(self):
        steps = measured(8000, 5000)
        entry = figures(steps)["stored_measurements_per_s"]
        low, high = analysis.bracket(baseline.search_results(steps), 2)
        self.assertEqual(entry["targets"], low)
        self.assertAlmostEqual(entry["value"], low * 0.81)
        # The limit is the one of the step above the reported value, not the collapse's.
        self.assertEqual(entry["limited_by"], "disk")
        self.assertIn(f"evidence of {high}", entry["evidence"])

    def test_storing_up_to_the_collapse_is_a_lower_bound(self):
        result = figures(measured(7777, 10**9))
        entry = result["stored_measurements_per_s"]
        self.assertEqual(entry["limited_by"], "cpu")
        self.assertEqual(entry["bound"], "polling")
        self.assertIn("polling saturated first", entry["evidence"])
        self.assertNotIn("bound", result["polled_targets_per_s"])
        self.assertNotIn("bound", figures(measured(8000, 5000))["stored_measurements_per_s"])

    def test_the_measurement_that_decided_a_failed_load_gives_its_limit(self):
        # 4000 failed storing twice: once on its own, with polling held, then together with
        # polling. The own failure decides: no polling bound, the backlog in the evidence.
        steps = [step(t) for t in (250, 500, 1000, 2000, 2500, 3100, 3900)]
        own = step(4000, storing=False)
        own["limited_by"], own["limit_evidence"] = "disk", "own failure"
        both = step(4000, polling=False)
        both["limit_evidence"] = "polling failure"
        steps += [own, both, step(4900, polling=False), step(4900, polling=False)]
        entry = figures(steps)["stored_measurements_per_s"]
        self.assertEqual(entry["targets"], 3900)
        self.assertNotIn("bound", entry)
        self.assertEqual(entry["limited_by"], "disk")
        self.assertIn("own failure", entry["evidence"])
        self.assertIn("backlog", entry["evidence"])

    def test_a_ramp_that_ends_at_its_maximum_is_a_lower_bound(self):
        steps = [step(t) for t, _, _ in search(10**9, 10**9, maximum=3000)]
        self.assertEqual(figures(steps)["polled_targets_per_s"]["bound"], "maximum")

    def test_a_step_without_all_its_files_does_not_count_for_storing(self):
        steps = measured(8000, 10**9, incomplete=(2000,))
        entry = figures(steps)["stored_measurements_per_s"]
        self.assertLess(entry["targets"], 2000)

    def test_the_resolution_is_reported(self):
        shares = baseline.resolution(measured(7777, 10**9))
        self.assertLessEqual(shares["polled_targets_per_s"], 0.03 + 50 / 7000)


class Rework3(unittest.TestCase):
    """The backlog wait, a load measured twice, and a run that aborts."""

    def test_the_backlog_wait_follows_the_confirmed_storing_failure(self):
        steps = [step(t) for t in (250, 500, 1000, 2000)] + [step(5000, storing=False)]
        # One failure, still to be measured again: every later step waits for the backlog.
        self.assertTrue(baseline.drain_before(steps, 6000))
        steps.append(step(5000, storing=False))
        self.assertFalse(baseline.drain_before(steps, 6000))
        self.assertTrue(baseline.drain_before(steps, 5000))
        self.assertTrue(baseline.drain_before(steps, 4000))

    def test_a_load_measured_twice_reports_the_measurement_that_sustained_it(self):
        steps = [step(t) for t in (250, 500, 1000, 2000)]
        failed = step(2500, polling=False, storing=False)
        failed["executions_per_s"] = failed["measurements_per_s"] = 10**6
        steps += [failed, step(2500), step(3100, polling=False), step(3100, polling=False)]
        result = figures(steps)
        self.assertEqual(result["polled_targets_per_s"]["targets"], 2500)
        self.assertAlmostEqual(result["polled_targets_per_s"]["value"], 2500 * 0.226)
        self.assertAlmostEqual(result["stored_measurements_per_s"]["value"], 2500 * 0.81)

    def test_an_aborted_run_reports_its_steps_and_does_not_decide(self):
        args = baseline.build_parser().parse_args(["run"])
        steps = measured(7777, 10**9)[:6]
        with tempfile.TemporaryDirectory() as work:
            out = os.path.join(work, "run.json")
            status = baseline.write_report(args, out, work, "now", {}, [], steps, None, None,
                                           {}, aborted="the restart lost state")
            with open(out, encoding="utf-8") as handle:
                report = json.load(handle)
            with open(os.path.join(work, "run.md"), encoding="utf-8") as handle:
                self.assertIn("ABORTED: the restart lost state", handle.read())
        self.assertEqual(status, 1)
        self.assertEqual(report["aborted"], "the restart lost state")
        self.assertEqual(len(report["steps"]), 6)
        report["hardware"]["boot_id"] = "a"
        quiet = dict(full_report(), hardware={"boot_id": "a"}, other_load_max_cores=0.1)
        report["other_load_max_cores"] = 0.1
        decided, _, reasons = analysis.verdict(quiet, report, analysis.compare(quiet, report),
                                               baseline.QUIET_CORES)
        self.assertFalse(decided)
        self.assertIn("the second run aborted", " ".join(reasons))


class FakeClock:
    """A clock that a sleep advances, so the retry bound is tested without waiting."""

    def __init__(self):
        self.now = 0.0

    def __call__(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class CredentialRace(unittest.TestCase):
    """A first use of a credential right after setting it may find the node without it."""

    def node(self, refusals, error="Got no credential for c in SnmpCredentials.php(30)"):
        calls = []

        def call():
            calls.append(1)
            if len(calls) <= refusals:
                raise baseline.phpnode.RpcError(f"snmp.scanRanges: {{'message': '{error}'}}")
            return 7
        return call, calls

    def test_the_call_is_retried_until_the_node_knows_the_credential(self):
        call, calls = self.node(3)
        clock = FakeClock()
        self.assertEqual(baseline.retry_while_no_credential(
            call, "snmp.scanRanges", clock=clock, sleep=clock.sleep), 7)
        self.assertEqual(len(calls), 4)
        self.assertEqual(clock.now, 3.0)

    def test_a_node_that_never_knows_the_credential_aborts_the_run(self):
        call, calls = self.node(10**6)
        clock = FakeClock()
        with self.assertRaises(baseline.CredentialTimeout) as caught:
            baseline.retry_while_no_credential(call, "snmp.scanRanges", clock=clock,
                                               sleep=clock.sleep)
        self.assertIn("still had no credential after 30 s", str(caught.exception))
        self.assertEqual(len(calls), 31)
        # Not an RPC error: measure_step does not swallow it as a refused step, and run()
        # writes the aborted report for it, as for every RuntimeError.
        self.assertNotIsInstance(caught.exception, baseline.phpnode.RpcError)
        self.assertIsInstance(caught.exception, RuntimeError)

    def test_a_timeout_in_a_step_ends_the_run_instead_of_counting_as_a_refused_step(self):
        class Node:
            args = baseline.build_parser().parse_args(["run"])
            work = "/"

            def rrd_files(self):
                return 0

            def set_targets(self, indices):
                raise baseline.CredentialTimeout("snmp.setKnownTargets: still no credential")

        with self.assertRaises(baseline.CredentialTimeout):
            baseline.measure_step(Node(), None, None, 1000, [10], None, 28)
        with self.assertRaises(baseline.CredentialTimeout):
            baseline.warm_up(Node(), 0, 100, {"files_per_target": 1, "file_mib": 0.001})

    def test_the_discovery_window_starts_with_the_accepted_attempt(self):
        snapshots = []

        class Usage:
            def snapshot(self):
                snapshots.append(len(snapshots))
                return {"n": len(snapshots)}

        class Node:
            credentials = {"public": "c"}
            answers = 0

            def start_simulator(self, *args, **kwargs):
                raise OSError("no sudo in the test")

            def rpc(self, method, params=None):
                if method == "snmp.scanRanges":
                    self.answers += 1
                    if self.answers <= 2:
                        raise baseline.phpnode.RpcError("Got no credential for c")
                    return 5
                return {"5": {"status": "finished", "sentPackets": 100, "durationSendMs": 50}}

        windows = []
        real_between, real_sleep = baseline.Usage.between, baseline.time.sleep
        baseline.Usage.between = staticmethod(lambda first, last: windows.append(
            (first, last)) or {"node": {"busiest_core": 0.1, "busiest_process": "p"},
                               "simulator": {"busiest_core": 0.1}, "machine_busy": 0.1,
                               "io_pressure": 0.0, "udp_drops": 0, "udp_drops_by_group": {}})
        baseline.time.sleep = lambda _s: None
        try:
            result = baseline.measure_discovery(Node(), Usage())
        finally:
            baseline.Usage.between, baseline.time.sleep = real_between, real_sleep
        self.assertEqual(result["credential_retries"], 2)
        self.assertIn("retried 2 times", result["evidence"])
        # Three attempts took a snapshot each; the window starts with the third, the accepted.
        self.assertEqual(windows[0][0], {"n": 3})

    def test_another_error_is_not_retried(self):
        call, calls = self.node(1, error="Method does not exist")
        with self.assertRaises(baseline.phpnode.RpcError):
            baseline.retry_while_no_credential(call, "snmp.scanRanges", sleep=lambda _s: None)
        self.assertEqual(len(calls), 1)


class FakeBench(baseline.Bench):
    """A Bench whose node and metric store are stand-ins, for the checks around a restart."""

    def __init__(self, before, after):
        self.states = [before, after]
        self.home, self.work, self.rrdcached = "/nonexistent/home", "/nonexistent", "/"
        self.calls = []

    def mapped_instances(self):
        return self.states[0][0]

    def rrd_files(self):
        return self.states[0][1]

    def stop_node(self):
        self.calls.append("stop")

    def start_node(self):
        self.calls.append("start")
        self.states.pop(0)

    def store_answers(self):
        return True

    def set_credentials(self):
        self.calls.append("credentials")


class Restart(unittest.TestCase):
    """A restart of the node must keep the metric store's files and their mapping."""

    def test_a_restart_that_keeps_the_store_goes_on(self):
        bench = FakeBench((1000, 1030), (1000, 1030))
        bench.restart_node()
        self.assertEqual(bench.calls, ["stop", "start", "credentials"])

    def test_a_restart_that_loses_the_mapping_aborts(self):
        for after in ((900, 1030), (1000, 1000)):
            with self.assertRaises(RuntimeError):
                FakeBench((1000, 1030), after).restart_node()


class MariaDb(unittest.TestCase):
    """The MariaDB of the PHP node and that of the Rust hub in MySQL mode. Both are installed
    with the user of the process, whom their clients connect as, for their administrator.
    Without the option the installation takes root where `USER` is not set."""

    def test_both_servers_are_installed_for_the_user_their_clients_connect_as(self):
        class Installed(Exception):
            pass

        for kind in (baseline.Bench, baseline.HubBench):
            with self.subTest(kind.__name__):
                bench = object.__new__(kind)
                bench.work = "work"
                with unittest.mock.patch.object(baseline.subprocess, "run",
                                                side_effect=Installed) as run:
                    with self.assertRaises(Installed):
                        bench.start_mariadb()
                command = run.call_args.args[0]
                self.assertEqual(command[0], "mariadb-install-db")
                self.assertIn(f"--auth-root-socket-user={getpass.getuser()}", command)


class Workdir(unittest.TestCase):
    """The harness removes only what it created, and one series at a time."""

    def test_a_path_matches_only_at_its_boundary(self):
        path = "/var/tmp/bench"
        for cmdline in (b"rrdcached\x00-b\x00/var/tmp/bench/run-1/metrics",
                        b"mariadbd\x00--datadir=/var/tmp/bench/run-1/mariadb",
                        b"sh\x00-c\x00setsid 'x' 'unix:///var/tmp/bench/run-1/r.sock'",
                        b"python3\x00--workdir\x00/var/tmp/bench"):
            self.assertTrue(baseline.names_path(cmdline, path), cmdline)
        for cmdline in (b"redis\x00/var/tmp/bench-old/redis.conf",
                        b"redis\x00/x/var/tmp/bench/redis.conf",
                        b"redis\x00/var/tmp/benchmark"):
            self.assertFalse(baseline.names_path(cmdline, path), cmdline)

    def test_only_processes_started_after_the_harness_are_reaped(self):
        with tempfile.TemporaryDirectory() as path:
            child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)", path])
            try:
                deadline = time.monotonic() + 5
                while child.pid not in baseline.naming(path) and time.monotonic() < deadline:
                    time.sleep(0.05)
                self.assertIn(child.pid, baseline.naming(path))
                self.assertIn(child.pid, baseline.naming(path, since=baseline.own_start_ticks()))
                # A process that ran before the harness is left alone.
                self.assertNotIn(child.pid, baseline.naming(path, since=10**15))
            finally:
                child.kill()
                child.wait()

    def test_a_directory_named_by_a_running_process_is_not_removed(self):
        with tempfile.TemporaryDirectory() as parent:
            base = os.path.join(parent, "work")
            baseline.prepare_workdir(base)
            child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)", base])
            try:
                deadline = time.monotonic() + 5
                while child.pid not in baseline.naming(base) and time.monotonic() < deadline:
                    time.sleep(0.05)
                with self.assertRaises(RuntimeError):
                    baseline.prepare_workdir(base)
            finally:
                child.kill()
                child.wait()

    def test_a_directory_without_the_marker_is_not_removed(self):
        with tempfile.TemporaryDirectory() as parent:
            base = os.path.join(parent, "work")
            os.makedirs(base)
            with open(os.path.join(base, "keep"), "w", encoding="utf-8") as handle:
                handle.write("not the harness's")
            with self.assertRaises(RuntimeError):
                baseline.prepare_workdir(base)
            self.assertTrue(os.path.exists(os.path.join(base, "keep")))

    def test_a_directory_with_the_marker_is_replaced(self):
        with tempfile.TemporaryDirectory() as parent:
            base = os.path.join(parent, "work")
            baseline.prepare_workdir(base)
            os.makedirs(os.path.join(base, "run-1"))
            baseline.prepare_workdir(base)
            self.assertEqual(os.listdir(base), [baseline.MARKER])

    def test_a_second_series_on_one_workdir_is_refused(self):
        with tempfile.TemporaryDirectory() as parent:
            base = os.path.join(parent, "work")
            held = baseline.lock_series(base)
            try:
                with self.assertRaises(RuntimeError):
                    baseline.lock_series(base)
            finally:
                held.close()
            baseline.lock_series(base).close()

    def test_too_little_free_space_is_refused(self):
        with self.assertRaises(RuntimeError):
            baseline.check_disk("/", 10**9, 2.7)
        baseline.check_disk("/", 1, 0.001)


def proc(ticks, children=0, ours=False, kernel=False):
    return {"ticks": ticks, "children": children, "ours": ours, "kernel": kernel}


class ForeignLoad(unittest.TestCase):
    """The load of other processes leaves out the benchmark and the kernel's own share."""

    def test_a_quiet_machine_counts_no_foreign_load(self):
        # The benchmark's processes are busy; the kernel's loopback work is in no process.
        first = {(10, 1): proc(1000, ours=True), (11, 1): proc(500, ours=True),
                 (1, 0): proc(50), (2, 0): proc(0, kernel=True)}
        last = {(10, 1): proc(7000, ours=True), (11, 1): proc(6500, ours=True),
                (1, 0): proc(52), (2, 0): proc(900, kernel=True)}
        cores = analysis.foreign_cores(first, last, 60.0, 100)
        self.assertLess(cores, baseline.QUIET_CORES)
        self.assertAlmostEqual(cores, 2 / 100 / 60)

    def test_other_processes_count(self):
        first = {(20, 5): proc(100, children=10), (30, 6): proc(0, ours=True)}
        last = {(20, 5): proc(3100, children=1210),  # busy, and reaped busy children
                (21, 9): proc(600),                   # started within the window
                (30, 6): proc(9000, ours=True)}
        self.assertAlmostEqual(analysis.foreign_cores(first, last, 60.0, 100),
                               (3000 + 1200 + 600) / 100 / 60)

    def test_a_reused_pid_is_a_new_process(self):
        first = {(20, 5): proc(5000)}
        last = {(20, 7): proc(300)}
        self.assertAlmostEqual(analysis.foreign_cores(first, last, 1.0, 100), 3.0)

    def test_the_harness_is_part_of_the_benchmark(self):
        seen = set()
        processes = baseline.all_processes("/nonexistent-workdir", 0, seen)
        mine = [key for key in processes if key[0] == os.getpid()]
        self.assertEqual(len(mine), 1)
        self.assertTrue(processes[mine[0]]["ours"])
        self.assertIn(mine[0], seen)

    def test_a_process_once_ours_stays_ours_when_pid_1_adopts_it(self):
        # PID 1 stands in for an orphan of the benchmark: once seen as ours, it stays ours.
        processes = baseline.all_processes("/nonexistent-workdir", 0, set())
        init = next(key for key in processes if key[0] == 1)
        self.assertFalse(processes[init]["ours"])
        self.assertTrue(baseline.all_processes("/nonexistent-workdir", 0, {init})[init]["ours"])

    def test_reaping_spares_the_shell_that_started_the_harness(self):
        spared = baseline.ancestors()
        self.assertIn(os.getpid(), spared)
        self.assertIn(os.getppid(), spared)


class Saturation(unittest.TestCase):
    """Criterion 3: at saturation the report names the limiting resource."""

    def step(self, executions_per_s, expected=100.0, failures=0):
        return {"executions_per_s": executions_per_s, "expected_executions_per_s": expected,
                "executions": int(executions_per_s * 60), "failures": failures}

    def test_saturation_by_rate_and_by_failures(self):
        self.assertFalse(analysis.is_saturated(self.step(95.0)))
        self.assertTrue(analysis.is_saturated(self.step(80.0)))
        self.assertTrue(analysis.is_saturated(self.step(99.0, failures=600)))

    def test_the_measurement_path_saturates_on_its_own(self):
        step = {"targets": 2000, "measurements_per_s": 1500.0}
        self.assertFalse(analysis.measurements_saturated(step, 0.8))
        self.assertTrue(analysis.measurements_saturated(step, 1.0))

    def test_each_resource_is_named(self):
        base = {"node_busiest_core": 0.3, "simulator_busiest_core": 0.2, "machine_busy": 0.2,
                "io_pressure": 0.0, "udp_drops": 0}
        cases = [
            ({"simulator_busiest_core": 0.97}, "simulator"),
            ({"simulator_udp_drops": 3}, "simulator"),
            ({"node_udp_drops": 40}, "cpu"),
            ({"udp_drops": 12}, "network"),
            ({"io_pressure": 0.4}, "disk"),
            ({"node_busiest_core": 0.99, "node_busiest_process": "poller"}, "cpu"),
            ({"machine_busy": 0.95}, "cpu"),
            ({"paced": "fixed send rate"}, "node pacing"),
            ({}, "not saturated"),
        ]
        for change, expected in cases:
            usage = dict(base, **change)
            limit, evidence = analysis.limiting_resource(usage)
            self.assertEqual(limit, expected, change)
            self.assertIn(limit, analysis.LIMITS)
            self.assertTrue(evidence)

    def test_a_saturated_simulator_wins_over_a_busy_node(self):
        limit, _ = analysis.limiting_resource({"node_busiest_core": 0.99,
                                               "simulator_busiest_core": 0.99})
        self.assertEqual(limit, "simulator")


class SimulatedScenarios(unittest.TestCase):
    """Criterion 4: a scenario without a recorded walk is marked as simulated from sample data."""

    scenarios = {"interfaceTraffic": ["1.3.6.1.2.1.31.1.1.1.6"], "sysInfo": ["1.3.6.1.2.1.1.5.0"]}

    def test_without_a_walk_every_scenario_is_simulated(self):
        origins = analysis.scenario_origins(self.scenarios)
        self.assertEqual(set(origins.values()), {analysis.SAMPLE_ORIGIN})
        self.assertEqual(sampledata.ORIGIN, analysis.SAMPLE_ORIGIN)

    def test_a_walk_marks_what_it_covers(self):
        origins = analysis.scenario_origins(self.scenarios, ["1.3.6.1.2.1.31.1.1.1.6.1"], "sw.snmprec")
        self.assertEqual(origins["interfaceTraffic"], "recorded walk sw.snmprec")
        self.assertEqual(origins["sysInfo"], "not covered by the recorded walk")

    def test_the_report_shows_the_origin(self):
        report = full_report()
        report["scenario_origins"] = analysis.scenario_origins(self.scenarios)
        self.assertIn(f"| sysInfo | {analysis.SAMPLE_ORIGIN} |", analysis.render_markdown(report))


class SampleData(unittest.TestCase):
    def test_records_are_sorted_and_carry_the_clock_only_when_asked(self):
        with_clock = sampledata.records(clock=True)
        keys = [tuple(int(p) for p in r.split("|")[0].split(".")) for r in with_clock]
        self.assertEqual(keys, sorted(keys))
        self.assertIn("1.3.6.1.2.1.1.6.0|4:clock|", with_clock)
        self.assertNotIn("1.3.6.1.2.1.1.6.0|4:clock|", sampledata.records(clock=False))


class Percentile(unittest.TestCase):
    def test_nearest_rank(self):
        values = list(range(1, 101))
        self.assertEqual(analysis.percentile(values, 0.5), 50)
        self.assertEqual(analysis.percentile(values, 0.99), 99)
        self.assertIsNone(analysis.percentile([], 0.5))

    def test_expected_rate(self):
        self.assertAlmostEqual(analysis.expected_executions_per_s(1000, [10, 60]), 116.6666, 3)


class RustNode(unittest.TestCase):
    """Ticket 13-metric-store: the Rust node under the same load and figures, and its
    comparison with the PHP node of the same window."""

    def report(self, stored, boot="b", load=0.1):
        report = full_report(100.0)
        report["figures"]["stored_measurements_per_s"]["value"] = stored
        report["hardware"] = {"boot_id": boot, "kernel": "k"}
        report["other_load_max_cores"] = load
        return report

    def versus(self, php, rust):
        with tempfile.TemporaryDirectory() as work:
            paths = []
            for name, report in (("php", php), ("rust", rust)):
                paths.append(os.path.join(work, f"{name}.json"))
                with open(paths[-1], "w", encoding="utf-8") as handle:
                    json.dump(report, handle)
            with contextlib.redirect_stdout(io.StringIO()) as out:
                status = baseline.versus(*paths)
            return status, out.getvalue()

    def test_the_rust_node_meets_the_baseline_when_it_stores_at_least_as_much(self):
        status, text = self.versus(self.report(2980.0), self.report(3100.0))
        self.assertEqual(status, 0)
        self.assertIn("| stored_measurements_per_s | 2,980.0 | 3,100.0 | 1.04 |", text)
        self.assertIn("| polled_targets_per_s | 100.0 | 100.0 | 1.00 | cpu / cpu | not judged by "
                      "ticket 13 |", text)
        self.assertIn("| end_to_end_latency_p50_ms | 100.0 | 100.0 | 1.00 | cpu / cpu | "
                      "informative |", text)
        status, text = self.versus(self.report(2980.0), self.report(2900.0))
        self.assertEqual(status, 1)
        self.assertIn("NOT met", text)

    def test_runs_of_two_boots_or_a_loud_window_decide_nothing(self):
        self.assertEqual(self.versus(self.report(1.0), self.report(2.0, boot="c"))[0], 1)
        self.assertEqual(self.versus(self.report(1.0), self.report(2.0, load=3.0))[0], 1)

    def test_the_stats_line_of_the_rust_node_gives_its_polls_and_drops(self):
        with tempfile.TemporaryDirectory() as work:
            args = baseline.build_parser().parse_args(["run", "--node", "rust"])
            bench = baseline.RustBench(args, work)
            with open(os.path.join(work, "node.log"), "w", encoding="utf-8") as handle:
                handle.write("imedge: node bench-rust starts as edge\n"
                             "<6>imedge: stats polls=10 poll_failures=1 queued=0 dropped=0\n"
                             "<6>imedge: stats polls=25 poll_failures=2 queued=7 dropped=3\n")
            self.assertEqual(bench.stats()["polls"], 25)
            self.assertEqual(bench.dropped(), 3)
            self.assertEqual(bench.failures_in_log(1), (1, 2))
            self.assertEqual(bench.target_id(3), f"127.0.0.1:{baseline.SIM_BASE_PORT + 3}")
            stream = baseline.RustStream(bench)
            stream.samples = [(1000, 10), (11000, 25), (21000, 40)]
            self.assertEqual(len(stream.window(1000, 21000)), 30)
            self.assertEqual(len(stream.window(0, 11000)), 25)
            # Between two samples the count is read by linear interpolation.
            self.assertEqual(len(stream.window(6000, 16000)), 15)

    def test_a_run_whose_service_stops_answering_is_reported_as_aborted_with_its_steps(self):
        # The first PHP run of the window of ticket 13 lost its report on a TimeoutError.
        step = {"targets": 250, "saturated": False, "polling_saturated": False,
                "measurements_saturated": False, "measurements_per_s": 200.0,
                "executions_per_s": 50.0}

        def search(bench, stream, usage, args, intervals, warmup, steps):
            steps.append(dict(step))
            raise TimeoutError("timed out")

        class Quiet(baseline.Bench):
            def start_mariadb(self):
                pass

            def start_simulators(self, endpoints):
                return []

            def configure_node(self):
                pass

        written = {}

        def write_report(args, out, workdir, started, php, chosen, steps, discovery, ingest,
                         warmup, aborted):
            written.update(steps=steps, aborted=aborted)
            return 1

        saved = (baseline.search_capacity, baseline.Bench, baseline.write_report,
                 baseline.fetch_php_node, baseline.scenario_intervals,
                 baseline.measure_discovery, baseline.measure_ingest, baseline.ResultStream)

        class Stream:
            stopping = False

            def __init__(self, bench):
                pass

            def start(self):
                pass

        try:
            baseline.search_capacity = search
            baseline.Bench = Quiet
            baseline.write_report = write_report
            baseline.fetch_php_node = lambda: {}
            baseline.scenario_intervals = lambda: [{"interval": 10}]
            baseline.measure_discovery = lambda bench, usage: None
            baseline.measure_ingest = lambda bench, usage: None
            baseline.ResultStream = Stream
            with tempfile.TemporaryDirectory() as work:
                args = baseline.build_parser().parse_args(["run"])
                with contextlib.redirect_stdout(io.StringIO()), \
                        contextlib.redirect_stderr(io.StringIO()):
                    status = baseline.run(args, os.path.join(work, "r.json"),
                                          os.path.join(work, "run-1"))
        finally:
            (baseline.search_capacity, baseline.Bench, baseline.write_report,
             baseline.fetch_php_node, baseline.scenario_intervals,
             baseline.measure_discovery, baseline.measure_ingest,
             baseline.ResultStream) = saved
        self.assertEqual(status, 1)
        self.assertEqual(written["steps"], [step])
        self.assertEqual(written["aborted"], "TimeoutError: timed out")


# The recorded window of 2026-12-01 (boot 52c51372), trimmed from its reports: the PHP node's
# ingest alone (`--only ingest`, 23:14:34) and the Rust hub (23:14:50), back to back. The hub was
# built from the commit "fix(bench): each change source links from a loopback address of its own",
# which a rebase rewrote before it merged; bc9847e6 of ticket 05 of the hub folds it in on main.
# The program's name in the evidence of RECORDED_HUB carries the short SHA of the rewritten commit,
# which no branch holds, as the run wrote it.
# RECORDED_LOAD is the `load` of the hub's report: its `lag_by_second` (600 samples), its `usage`,
# and 99 of its 100 positions are left out; every value kept is as the run wrote it.
RECORDED_BOOT = {"boot_id": "52c51372-dd46-4c93-bfa6-b5eef5358815",
                 "kernel": "6.1.0-recorded.x86_64"}
RECORDED_LOAD = {
    "nodes": 100, "rate": 1000.0, "pushed": 600000, "seconds": 600.001946704, "lag_max_s": 0.107,
    "lag_max_node": "fdf3f8ba-d181-54f0-9e3a-318c37771aa8", "drained_below_s": 2.0,
    "drain_s": 5.805e-06, "unconfirmed": [],
    "positions": [{"newest": "1796167499258-0", "node": "074871b5-0738-5fbd-8c50-0e1a2e8d0a39",
                   "stored": "1796167499258-0"}],
}
RECORDED_HUB = {
    "started": "2026-12-01T23:14:50+00:00", "node": "hub", "hardware": RECORDED_BOOT,
    "settings": {"writer": {"journal_mode": "wal", "synchronous": "FULL"}},
    "figures": {"central_db_changes_per_s": {
        "value": 37595.31159636379, "limited_by": "cpu",
        "evidence": "200000 of a backlog of 200000 changes of one node over the hub link stored "
                    "in 5.3 s from the hub's first read to its read from the last change, "
                    "position 1796166893600-200000 confirmed by the hub; imedge-hub-4ca4748 "
                    "used 90% of a core"}},
    "measured": ["central_db_changes_per_s"], "other_load_max_cores": 0.09726724107086057,
}
RECORDED_PHP = {
    "started": "2026-12-01T23:14:34+00:00", "hardware": RECORDED_BOOT,
    "figures": {"central_db_changes_per_s": {
        "value": 21520.272684692405, "limited_by": "not saturated",
        "evidence": "188867 of a backlog of 200000 changes in the ingest stream applied in 8.8 s "
                    "after the push; no resource reached its threshold; the inventory streamer "
                    "applies one statement per change in a single process"}},
    "measured": ["central_db_changes_per_s"], "other_load_max_cores": 0.15249999689197377,
}


class RustHub(unittest.TestCase):
    """Ticket 05 of the hub: the Rust hub's changes per second against the PHP node's (Q-1), and
    its scale of 100 nodes at 1,000 changes per second (Q-6), decided from recorded runs.

    Verifies: Q-1, Q-6
    """

    def hub_report(self, changes, boot="b", load=0.1, scale=None):
        return {"node": "hub", "hardware": {"boot_id": boot, "kernel": "k"},
                "other_load_max_cores": load, "measured": ["central_db_changes_per_s"],
                "settings": {"writer": {"journal_mode": "wal", "synchronous": "FULL"}},
                "scale": scale or analysis.hub_scale(RECORDED_LOAD),
                "figures": {"central_db_changes_per_s": {
                    "value": changes, "limited_by": "not saturated", "evidence": "e"}}}

    def php_report(self, changes):
        report = full_report(100.0)
        report["figures"]["central_db_changes_per_s"]["value"] = changes
        report["hardware"] = {"boot_id": "b", "kernel": "k"}
        report["other_load_max_cores"] = 0.1
        return report

    def test_the_hub_meets_the_baseline_when_it_stores_at_least_as_many_changes(self):
        status, text = RustNode.versus(self, self.php_report(19169.1), self.hub_report(25000.0))
        self.assertEqual(status, 0, text)
        self.assertIn("# PHP node versus Rust hub", text)
        self.assertIn("| central_db_changes_per_s | 19,169.1 | 25,000.0 | 1.30 |", text)
        self.assertIn("| stored_measurements_per_s | 100.0 | n/a | n/a | cpu / None | not judged "
                      "by ticket 05 of the hub |", text)
        self.assertIn("synchronous': 'FULL'", text)
        self.assertIn("scale of Q-6: held", text)
        status, text = RustNode.versus(self, self.php_report(19169.1), self.hub_report(19000.0))
        self.assertEqual(status, 1)
        self.assertIn("| central_db_changes_per_s | 19,169.1 | 19,000.0 | 0.99 | cpu "
                      "/ not saturated | NOT met |", text)

    def test_the_rust_node_is_still_held_to_its_stored_measurements(self):
        status, text = RustNode.versus(self, self.php_report(19169.1),
                                       RustNode.report(self, 3100.0))
        self.assertEqual(status, 0, text)
        self.assertIn("| central_db_changes_per_s | 19,169.1 | 100.0 | 0.01 | cpu / cpu | not "
                      "judged by ticket 13 |", text)

    def test_a_hub_run_of_another_boot_or_a_loud_window_decides_nothing(self):
        php = self.php_report(1.0)
        self.assertEqual(RustNode.versus(self, php, self.hub_report(2.0, boot="c"))[0], 1)
        self.assertEqual(RustNode.versus(self, php, self.hub_report(2.0, load=3.0))[0], 1)

    def test_an_aborted_hub_run_decides_nothing(self):
        # The run of 2026-12-01 aborted in its load after measuring the backlog; versus met it.
        aborted = dict(self.hub_report(44798.3), aborted="RuntimeError: the sources failed")
        status, text = RustNode.versus(self, self.php_report(21894.2), aborted)
        self.assertEqual(status, 1)
        self.assertIn("Rust run aborted: RuntimeError: the sources failed; the comparison "
                      "decides nothing.", text)

    def test_the_recorded_window_meets_the_baseline(self):
        hub = dict(RECORDED_HUB, scale=analysis.hub_scale(RECORDED_LOAD))
        status, text = RustNode.versus(self, RECORDED_PHP, hub)
        self.assertEqual(status, 0, text)
        self.assertIn("| central_db_changes_per_s | 21,520.3 | 37,595.3 | 1.75 | not saturated "
                      "/ cpu | met |", text)
        self.assertIn("same boot: True", text)
        self.assertIn("scale of Q-6: held; 100 nodes pushed 600000 changes in 600.0 s", text)

    def test_a_hub_not_as_it_ships_or_short_of_the_scale_decides_nothing(self):
        php = self.php_report(1.0)
        for writer in (None, {"journal_mode": "wal", "synchronous": "NORMAL"}):
            report = self.hub_report(2.0)
            report["settings"]["writer"] = writer
            status, text = RustNode.versus(self, php, report)
            self.assertEqual(status, 1, writer)
            self.assertIn("not synchronous=FULL as it ships", text)
        report = self.hub_report(2.0)
        del report["settings"]
        self.assertEqual(RustNode.versus(self, php, report)[0], 1)
        for scale in ({"held": False, "evidence": "e"}, None):
            report = self.hub_report(2.0)
            report["scale"] = scale
            status, text = RustNode.versus(self, php, report)
            self.assertEqual(status, 1, scale)
            self.assertIn("scale of Q-6: NOT held", text)

    def test_a_second_report_of_the_php_node_decides_nothing(self):
        status, text = RustNode.versus(self, self.php_report(1.0),
                                       dict(self.php_report(2.0), node="php"))
        self.assertEqual(status, 1)
        self.assertIn("not of a Rust run", text)

    def test_a_load_smaller_than_that_of_q6_holds_nothing(self):
        for change, why in ((dict(nodes=3), "3 nodes, fewer than 100"),
                            (dict(nodes=None), "fewer than 100"),
                            (dict(seconds=10.0), "less than 600 s"),
                            (dict(seconds=None), "less than 600 s"),
                            (dict(pushed=300000), "fewer than 1,000 changes/s over 600 s"),
                            (dict(pushed=None), "fewer than 1,000 changes/s")):
            scale = analysis.hub_scale(dict(RECORDED_LOAD, **change))
            self.assertFalse(scale["held"], change)
            self.assertIn(why, scale["evidence"])
        self.assertTrue(analysis.hub_scale(dict(RECORDED_LOAD, nodes=100, seconds=600.0,
                                                pushed=600000))["held"], "the bounds hold")

    def test_the_report_names_how_the_hub_binary_is_linked(self):
        def elf(segments):
            # A little-endian ELF64 header, its program headers at 64, then the interpreter.
            header = bytearray(64)
            header[:6] = b"\x7fELF\x02\x01"
            struct.pack_into("<Q", header, 0x20, 64)
            struct.pack_into("<HH", header, 0x36, 56, len(segments))
            table = bytearray()
            loader = b"/lib/ld-musl-x86_64.so.1\0"
            for kind in segments:
                entry = bytearray(56)
                struct.pack_into("<IIQ", entry, 0, kind, 4, 64 + 56 * len(segments))
                struct.pack_into("<Q", entry, 32, len(loader))
                table += entry
            return bytes(header + table + loader)

        with tempfile.TemporaryDirectory() as work:
            path = os.path.join(work, "imedge-hub")
            for segments, build in (([6, 1], "static"),
                                    ([6, 3, 1], "dynamic, /lib/ld-musl-x86_64.so.1")):
                with open(path, "wb") as handle:
                    handle.write(elf(segments))
                self.assertEqual(baseline.binary_build(path), build)
            with open(path, "wb") as handle:
                handle.write(b"#!/bin/sh\n")
            self.assertIsNone(baseline.binary_build(path))
            self.assertIsNone(baseline.binary_build(os.path.join(work, "missing")))

    def test_the_recorded_load_holds_the_scale(self):
        scale = analysis.hub_scale(RECORDED_LOAD)
        self.assertTrue(scale["held"], scale)
        self.assertIn("100 nodes pushed 600000 changes", scale["evidence"])

    def test_a_lag_beyond_10_s_a_slow_drain_or_an_unconfirmed_position_fails_the_scale(self):
        for change, why in ((dict(lag_max_s=10.5), "more than 10 s"),
                            (dict(lag_max_s=None), "more than 10 s"),
                            (dict(drain_s=61.0), "not within 60 s"),
                            (dict(drain_s=None), "not within 60 s"),
                            (dict(unconfirmed=[{"node": "n"}]), "does not confirm"),
                            (dict(unconfirmed=None), "does not confirm")):
            scale = analysis.hub_scale(dict(RECORDED_LOAD, **change))
            self.assertFalse(scale["held"], change)
            self.assertIn(why, scale["evidence"])
        self.assertTrue(analysis.hub_scale(dict(RECORDED_LOAD, lag_max_s=10.0,
                                                drain_s=60.0))["held"], "the bounds hold")

    def test_a_report_of_the_ingest_alone_misses_only_what_it_measured(self):
        report = self.hub_report(25000.0)
        self.assertEqual(analysis.missing_figures(report), [])
        report["figures"]["central_db_changes_per_s"]["value"] = None
        self.assertEqual(analysis.missing_figures(report), ["central_db_changes_per_s"])
        self.assertIn("central_db_changes_per_s", analysis.missing_figures(full_report() | {
            "figures": {}}))

    def test_the_markdown_names_the_writer_and_the_scale(self):
        text = analysis.render_markdown(self.hub_report(25000.0))
        self.assertIn("# The Rust hub under the backlog of the baseline", text)
        self.assertIn("journal_mode=wal synchronous=FULL", text)
        self.assertIn("Scale of Q-6: held", text)
        self.assertNotIn("Steps of the ramp", text)

    def test_the_markdown_names_the_servers_settings_of_the_mysql_mode(self):
        report = self.hub_report(25000.0)
        report["settings"]["writer"] = {"store": "mysql", "innodb_flush_log_at_trx_commit": "1",
                                        "sync_binlog": "1", "log_bin": "ON"}
        text = analysis.render_markdown(report)
        self.assertIn("MySQL mode, innodb_flush_log_at_trx_commit=1 sync_binlog=1 log_bin=ON",
                      text)
        self.assertNotIn("journal_mode", text)

    def test_a_hub_in_mysql_mode_decides_only_on_a_server_that_keeps_each_commit(self):
        php = self.php_report(1.0)
        for flush, sync, log_bin, durable in (("1", "0", "OFF", True), ("1", "1", "ON", True),
                                              ("2", "0", "OFF", False), ("1", "0", "ON", False),
                                              (None, None, None, False)):
            writer = {"store": "mysql", "innodb_flush_log_at_trx_commit": flush,
                      "sync_binlog": sync, "log_bin": log_bin}
            self.assertEqual(baseline.hub_durable(writer), durable, writer)
            report = self.hub_report(2.0)
            report["settings"]["writer"] = writer
            status, text = RustNode.versus(self, php, report)
            self.assertEqual(status, 0 if durable else 1, writer)
            self.assertEqual("nor a MySQL server that keeps each commit" in text, not durable)

    def test_the_figure_of_the_hub_says_how_it_was_measured(self):
        ingest = {"changes": 200000, "drained": 200000, "seconds": 8.0, "changes_per_s": 25000.0,
                  "hub_position": "1-200000", "limited_by": "not saturated", "evidence": "x"}
        figure = baseline.ingest_figure(ingest, "hub")
        self.assertEqual(figure["value"], 25000.0)
        self.assertIn("over the hub link stored in 8.0 s from the hub's first read",
                      figure["evidence"])
        self.assertIn("after the push", baseline.ingest_figure(ingest)["evidence"])

    def test_the_options_of_the_hub_and_of_the_ingest_alone(self):
        args = baseline.build_parser().parse_args(["run", "--node", "hub", "--hub-nodes", "3"])
        self.assertEqual((args.node, args.hub_nodes, args.hub_rate, args.hub_seconds),
                         ("hub", 3, 1000.0, 600))
        self.assertTrue(args.load_binary.endswith("imedge-hub-load"))
        self.assertEqual((args.hub_store, args.hub_log_bin), ("sqlite", False))
        args = baseline.build_parser().parse_args(["run", "--node", "hub", "--hub-store", "mysql",
                                                   "--hub-log-bin"])
        self.assertEqual((args.hub_store, args.hub_log_bin), ("mysql", True))
        self.assertEqual(baseline.build_parser().parse_args(["run", "--only", "ingest"]).only,
                         "ingest")


# The runs of ticket 04 of the spec async-snmp-from-its-release (2026-12-30, one boot), trimmed to
# the figures the Rust node measures at the reference load of 1,000 targets: base-2, the build of
# 59ecdc39, and main-2, the build of 5f64ce79. The memory fell 23 %, the CPU rose 37 %.
def rust_report(stored, polled, cpu, memory, measured=True):
    report = {"node": "rust", "hardware": {"boot_id": "boot-04", "kernel": "k"},
              "other_load_max_cores": 0.014, "figures": {
                  "stored_measurements_per_s": {"value": stored, "limited_by": "not saturated",
                                                "targets": 1250, "bound": "maximum"},
                  "polled_targets_per_s": {"value": polled, "limited_by": "not saturated",
                                           "targets": 1250, "bound": "maximum"},
                  "cpu_cores_per_1000_targets": {"value": cpu, "limited_by": "not saturated",
                                                 "targets": 1000},
                  "memory_mib_per_1000_targets": {"value": memory, "limited_by": "not saturated",
                                                  "targets": 1000}}}
    for figure in analysis.FIGURES:
        report["figures"].setdefault(figure["key"], {"value": None, "limited_by": "not saturated"})
    if measured:
        report["measured"] = list(analysis.RUST_NODE_MEASURED)
    return report


BASE_2 = rust_report(1016.3, 278.2, 0.035, 183.1)
MAIN_2 = rust_report(1017.1, 280.8, 0.048, 141.4)


class TwoBuilds(unittest.TestCase):
    """Ticket 05 of the revision of 2026-12-30: two builds of the Rust node, each report naming
    the commit of its binary and the figures it measures, compared in the direction that is
    worse."""

    def write(self, work, *reports):
        paths = []
        for index, report in enumerate(reports):
            paths.append(os.path.join(work, f"r{index}.json"))
            with open(paths[-1], "w", encoding="utf-8") as handle:
                json.dump(report, handle)
        return paths

    def test_the_rust_node_names_the_commit_of_its_binary_or_unknown(self):
        head = baseline.first_line(["git", "-C", REPO, "rev-parse", "HEAD"])
        args = baseline.build_parser().parse_args(
            ["run", "--node", "rust", "--rust-commit", "59ecdc39"])
        software = baseline.rust_node_software(args)
        self.assertEqual(software["commit"], "59ecdc39")
        self.assertEqual(software["checkout"], head)
        args = baseline.build_parser().parse_args(["run", "--node", "rust"])
        software = baseline.rust_node_software(args)
        self.assertEqual(software["commit"], "unknown")
        self.assertNotEqual(software["commit"], head)

    def test_the_report_of_the_rust_node_lists_what_it_measures(self):
        with tempfile.TemporaryDirectory() as work:
            args = baseline.build_parser().parse_args(["run", "--node", "rust"])
            out = os.path.join(work, "r.json")
            with contextlib.redirect_stdout(io.StringIO()), \
                    contextlib.redirect_stderr(io.StringIO()):
                baseline.write_report(args, out, work, "now", {}, [], [], None, None, {})
            with open(out, encoding="utf-8") as handle:
                report = json.load(handle)
        self.assertEqual(report["measured"], list(analysis.RUST_NODE_MEASURED))
        self.assertEqual(analysis.missing_figures(report), list(analysis.RUST_NODE_MEASURED))

    def test_compare_judges_only_the_figures_the_rust_node_measures(self):
        # The reports of ticket 04 list no figures they measured; their node names them.
        for first, second in ((BASE_2, rust_report(1016.7, 278.1, 0.034, 182.5)),
                              (rust_report(1016.3, 278.2, 0.035, 183.1, measured=False),
                               rust_report(1016.7, 278.1, 0.034, 182.5, measured=False))):
            rows = analysis.compare(first, second)
            self.assertEqual([row[0] for row in rows], list(analysis.RUST_NODE_MEASURED))
            self.assertEqual(analysis.verdict(first, second, rows, baseline.QUIET_CORES)[:2],
                             (True, True))
            with tempfile.TemporaryDirectory() as work:
                with contextlib.redirect_stdout(io.StringIO()) as out:
                    status = baseline.compare_reports(*self.write(work, first, second), 0.10)
            self.assertEqual(status, 0, out.getvalue())
            self.assertIn("criterion 2: met", out.getvalue())
            self.assertNotIn("| discovered_addresses_per_s |", out.getvalue())

    def test_the_memory_that_fell_is_better_and_the_cpu_that_rose_is_worse(self):
        rows = {row[0]: row for row in analysis.compare_builds(BASE_2, MAIN_2)}
        self.assertEqual(list(rows), list(analysis.RUST_NODE_MEASURED))
        self.assertEqual(rows["memory_mib_per_1000_targets"][4], "better")
        self.assertAlmostEqual(rows["memory_mib_per_1000_targets"][3], -0.228, places=3)
        self.assertEqual(rows["cpu_cores_per_1000_targets"][4], "worse")
        self.assertAlmostEqual(rows["cpu_cores_per_1000_targets"][3], 0.371, places=3)
        self.assertEqual(rows["stored_measurements_per_s"][4], "within")
        self.assertEqual(rows["polled_targets_per_s"][4], "within")
        with tempfile.TemporaryDirectory() as work:
            with contextlib.redirect_stdout(io.StringIO()) as out:
                status = baseline.compare_build_reports(*self.write(work, BASE_2, MAIN_2), 0.10)
        text = out.getvalue()
        self.assertEqual(status, 1, text)
        self.assertIn("| memory_mib_per_1000_targets | 183.1 | 141.4 | -22.8% | better |", text)
        self.assertIn("| cpu_cores_per_1000_targets | 0.035 | 0.048 | +37.1% | WORSE |", text)
        self.assertIn("each figure judged only in the direction that is worse", text)
        self.assertIn("Base unknown binary of an unknown commit", text)
        self.assertIn("two builds: worse beyond 10%: cpu_cores_per_1000_targets", text)
        self.assertNotIn("criterion 2:", text)

    def test_a_figure_that_got_better_never_fails(self):
        better = rust_report(1500.0, 400.0, 0.020, 100.0)
        rows = analysis.compare_builds(BASE_2, better)
        self.assertEqual({row[4] for row in rows}, {"better"})
        with tempfile.TemporaryDirectory() as work:
            with contextlib.redirect_stdout(io.StringIO()) as out:
                status = baseline.compare_build_reports(*self.write(work, BASE_2, better), 0.10)
        self.assertEqual(status, 0, out.getvalue())
        self.assertIn("two builds: no figure got worse beyond 10%", out.getvalue())

    def test_a_missing_value_or_another_load_fails_the_builds(self):
        missing = rust_report(1017.1, 280.8, None, 141.4)
        moved = rust_report(1017.1, 280.8, 0.035, 141.4)
        moved["figures"]["cpu_cores_per_1000_targets"]["targets"] = 500
        for second in (missing, moved):
            rows = {row[0]: row for row in analysis.compare_builds(BASE_2, second)}
            self.assertEqual(rows["cpu_cores_per_1000_targets"][4], "not comparable")

    def run_rust(self, *options):
        """The software a run of the Rust node hands to its report, with the node, the
        simulators, and the search left out."""
        written = {}

        class Quiet(baseline.RustBench):
            def start_simulators(self, endpoints):
                return []

            def configure_node(self):
                pass

        class Stream:
            stopping = False

            def __init__(self, bench):
                pass

            def start(self):
                pass

        def write_report(args, out, workdir, started, php, *rest):
            written["php"] = php
            return 0

        names = ("RustBench", "RustStream", "write_report", "fetch_php_node",
                 "scenario_intervals", "search_capacity")
        saved = {name: getattr(baseline, name) for name in names}
        try:
            baseline.RustBench, baseline.RustStream = Quiet, Stream
            baseline.write_report = write_report
            baseline.fetch_php_node = lambda: {}
            baseline.scenario_intervals = lambda: [{"interval": 10}]
            baseline.search_capacity = lambda *args: None
            with tempfile.TemporaryDirectory() as work:
                args = baseline.build_parser().parse_args(["run", "--node", "rust", *options])
                with contextlib.redirect_stdout(io.StringIO()), \
                        contextlib.redirect_stderr(io.StringIO()):
                    baseline.run(args, os.path.join(work, "r.json"), os.path.join(work, "run-1"))
        finally:
            for name, value in saved.items():
                setattr(baseline, name, value)
        return written["php"]["rust_node"]

    def test_a_run_of_the_rust_node_writes_the_commit_of_its_binary(self):
        head = baseline.first_line(["git", "-C", REPO, "rev-parse", "HEAD"])
        self.assertEqual(self.run_rust("--rust-commit", "59ecdc39")["commit"], "59ecdc39")
        software = self.run_rust()
        self.assertEqual((software["commit"], software["checkout"]), ("unknown", head))

    def test_the_comparison_of_two_builds_names_the_commit_of_each_binary(self):
        base, new = json.loads(json.dumps(BASE_2)), json.loads(json.dumps(MAIN_2))
        for report, binary, commit in ((base, "imedge-base", "59ecdc39"),
                                       (new, "imedge-main", "5f64ce79")):
            report["software"] = {"php_node": {"rust_node": {
                "binary": binary, "commit": commit, "checkout": "5f64ce79"}}}
        with tempfile.TemporaryDirectory() as work:
            with contextlib.redirect_stdout(io.StringIO()) as out:
                baseline.compare_build_reports(*self.write(work, base, new), 0.10)
        self.assertIn("Base imedge-base of commit 59ecdc39, the harness in 5f64ce79, new "
                      "imedge-main of commit 5f64ce79", out.getvalue())

    def test_reports_of_two_kinds_decide_nothing(self):
        # A Rust node against the Rust hub shares no figure; against the PHP node it shares four.
        hub = {"node": "hub", "hardware": BASE_2["hardware"], "other_load_max_cores": 0.01,
               "measured": ["central_db_changes_per_s"],
               "figures": {"central_db_changes_per_s": {"value": 1.0, "limited_by": "cpu"}}}
        php = dict(full_report(100.0), hardware=BASE_2["hardware"], other_load_max_cores=0.01)
        for other in (hub, php):
            reasons = analysis.undecided(BASE_2, other, baseline.QUIET_CORES)
            self.assertTrue(any("measured other figures" in r for r in reasons), reasons)
            with tempfile.TemporaryDirectory() as work:
                paths = self.write(work, BASE_2, other)
                with contextlib.redirect_stdout(io.StringIO()) as out:
                    self.assertEqual(baseline.compare_reports(*paths, 0.10), 1)
                    self.assertEqual(baseline.compare_build_reports(*paths, 0.10), 1)
            self.assertIn("criterion 2: NOT DECIDED", out.getvalue())
            self.assertIn("two builds: NOT DECIDED", out.getvalue())

    def test_an_informative_figure_never_fails_two_builds(self):
        base, new = full_report(100.0), full_report(100.0)
        new["figures"]["end_to_end_latency_p99_ms"]["value"] = None
        new["figures"]["end_to_end_latency_p50_ms"]["targets"] = 500
        base["figures"]["end_to_end_latency_p50_ms"]["targets"] = 1000
        rows = {row[0]: row for row in analysis.compare_builds(base, new)}
        self.assertEqual(rows["end_to_end_latency_p99_ms"][4], "informative")
        self.assertEqual(rows["end_to_end_latency_p50_ms"][4], "informative")
        self.assertIn("different loads", rows["end_to_end_latency_p50_ms"][5])

    def test_worse_and_not_comparable_are_named_apart(self):
        new = rust_report(1017.1, 280.8, 0.048, None)
        with tempfile.TemporaryDirectory() as work:
            with contextlib.redirect_stdout(io.StringIO()) as out:
                baseline.compare_build_reports(*self.write(work, BASE_2, new), 0.10)
        self.assertIn("two builds: worse beyond 10%: cpu_cores_per_1000_targets", out.getvalue())
        self.assertIn("two builds: not comparable: memory_mib_per_1000_targets", out.getvalue())

    def test_the_options_of_two_builds_belong_to_the_rust_node(self):
        for option in (["--rust-commit", "abc"], ["--compare-build", "base.json"]):
            for node in ("php", "hub"):
                with contextlib.redirect_stderr(io.StringIO()) as err, \
                        self.assertRaises(SystemExit) as raised:
                    baseline.main(["run", "--node", node, *option])
                self.assertEqual(raised.exception.code, 2)
                self.assertIn("--node rust", err.getvalue())

    def test_two_hub_runs_or_two_runs_of_the_ingest_alone_meet_criterion_2(self):
        # The maintainer kept the filter for every node: a pair is judged on what both measured.
        hub = {"node": "hub", "hardware": BASE_2["hardware"], "other_load_max_cores": 0.01,
               "measured": ["central_db_changes_per_s"],
               "figures": {"central_db_changes_per_s": {"value": 37595.3, "limited_by": "cpu"}}}
        ingest = dict(RECORDED_PHP, hardware=BASE_2["hardware"])
        for first in (hub, ingest):
            second = json.loads(json.dumps(first))
            second["figures"]["central_db_changes_per_s"]["value"] *= 1.05
            with tempfile.TemporaryDirectory() as work:
                with contextlib.redirect_stdout(io.StringIO()) as out:
                    status = baseline.compare_reports(*self.write(work, first, second), 0.10)
            self.assertEqual(status, 0, out.getvalue())
            self.assertIn("criterion 2: met", out.getvalue())
            self.assertIn("| central_db_changes_per_s |", out.getvalue())

    def test_the_options_of_the_two_builds(self):
        args = baseline.build_parser().parse_args(
            ["run", "--node", "rust", "--compare-build", "base.json", "--rust-commit", "abc"])
        self.assertEqual((args.compare_build, args.rust_commit), ("base.json", "abc"))
        args = baseline.build_parser().parse_args(["compare-build", "a.json", "b.json"])
        self.assertEqual((args.command, args.base, args.new), ("compare-build", "a.json", "b.json"))


if __name__ == "__main__":
    unittest.main()
