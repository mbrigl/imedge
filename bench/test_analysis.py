"""Self-test of the benchmark's analysis: the figures it reports, how it compares two runs, what it
names as the limit, and how it marks simulated scenarios. Run by scripts/test-bench-baseline.sh.

Verifies: Q-1
"""

import os
import re
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import analysis  # noqa: E402
import sampledata  # noqa: E402

REPO = os.path.dirname(HERE)


def q1_items():
    with open(os.path.join(REPO, "docs", "SPECIFICATION.md"), encoding="utf-8") as handle:
        text = handle.read()
    item = re.search(r"\*\*Q-1\*\*(.*?)(?=\n- \*\*Q-2\*\*)", text, re.S).group(1)
    listed = " ".join(item.split()).split("hardware:", 1)[1].rstrip(".")
    parts = re.split(r",\s+(?:and\s+)?", listed)
    return [p.strip() for p in parts if p.strip()]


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


if __name__ == "__main__":
    unittest.main()
