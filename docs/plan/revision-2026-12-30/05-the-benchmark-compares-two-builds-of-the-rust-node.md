# Ticket: The benchmark compares two builds of the Rust node by what each measured

## What to build

Ticket 04 of the spec `async-snmp-from-its-release` compared the Rust node before and after the
move with `scripts/bench-baseline.sh --node rust` and `--compare`. Its hand-off names three gaps of
the harness, which the maintainer bridged by hand:

- **The commit.** `run` in `bench/baseline.py` records under `software.rust_node.commit` the
  `HEAD` of the checkout the harness runs in. Both nodes ran from the checkout of `main`, so both
  reports named 5f64ce79, while the base binary came from a worktree of 59ecdc39. The hand-off
  names the binary of each run by hand.
- **The figures.** A report of the Rust node lists no `measured` figures, as a report of the hub
  or of `--only ingest` does. So `analysis.compare` judges discovery, scenario latency, and the
  central database, which the Rust node does not offer, as "a value is missing". Every pair of
  Rust runs then reads "criterion 2: not met".
- **The direction.** `analysis.compare` judges the absolute deviation. This is right for
  criterion 2, two runs of one node that must agree. The spec's comparison of two builds asks
  something else: a figure that got worse beyond the tolerance stops the merge, and one that got
  better is reported. The memory of the second run of `main`, 23 % lower, read "NO".

This ticket makes the report of the Rust node record the commit its binary was built from, or
says that it is unknown. The report lists the figures the Rust node measures. The comparison of
two builds judges each figure in the direction that is worse, and says so in its output, apart
from criterion 2. How the harness learns the binary's commit is the session's to choose: a version
string of the build, a sidecar file, or an option of the wrapper.

## Acceptance criteria

- [ ] Given a report of the Rust node whose binary was built from another commit than the checkout,
      when it is written, then its `software.rust_node` names the binary's commit, or names it as
      unknown, never the checkout's `HEAD` as the binary's.
- [ ] Given two reports of the Rust node, when `--compare` runs, then no figure the Rust node does
      not measure is judged, and criterion 2 is decided on the figures it does measure.
- [ ] Given two builds whose memory per 1,000 targets fell 23 % and whose CPU rose 37 %, when the
      comparison of two builds runs, then it reports the memory as better and the CPU as worse
      beyond the tolerance; the case is a fixture of `bench/test_analysis.py`.
- [ ] Given the self-test of the benchmark, when `nuc gate` runs it, then it passes.

## Read first

- Touches: `bench/baseline.py` (`run` and the report it builds, `compare_reports`),
  `bench/analysis.py` (`compare`, `verdict`, `missing_figures`), `bench/test_analysis.py`,
  `scripts/bench-baseline.sh` and `scripts/test-bench-baseline.sh` where an option changes.
- [OPS-baseline-benchmark-on-instruction](../../adr/OPS-baseline-benchmark-on-instruction.md).
- The hand-off commit of pull request #78: its table, its *Doubts*, and its last note on the
  report's commit field.
- `docs/ARCHITECTURE.md`, the *Baseline benchmark* entry.

## Blocked by

- None (can start immediately)

## Mode

with the human: whether the comparison of two builds judges in one direction is the maintainer's
rule, so far written only in the closed spec's *Testing decisions*, and the maintainer decides
whether it becomes a mode of the harness or stays a judgement of each hand-off.

Decided by the maintainer on 2026-12-31: the comparison of two builds is a mode of its own of the
harness, apart from criterion 2. It judges each figure only in the direction that is worse: a
figure worse beyond the tolerance fails, and one that got better is reported, never failed.

Review: shared. It touches none of the parts OPS-claude-code-splits-reviews §8 names.
