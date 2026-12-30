# Ticket: the throughput compared before and after the move

## What to build

The maintainer knows that the move to async-snmp 0.20.2 keeps the throughput of Q-1. The baseline
benchmark runs on the node of the base and on the node of the `feat/` branch, on the same hardware
in one quiet window. No decisive figure of the `feat/` node may be worse than the base by more
than the tolerance of the comparison. The result goes into the pull request of the `feat/` branch.

## Acceptance criteria

- [ ] Given the node built from the base and the node built from the `feat/` branch, when the
      baseline benchmark runs on each on the maintainer's instruction, then each run exits 0.
- [ ] Given the two reports of one boot, both quiet, when the benchmark compares them, then no
      decisive figure of the `feat/` node is worse than the base by more than the tolerance; a
      figure better by more than it is reported and does not fail the move.
- [ ] Given a figure that falls further, when the session reports it, then it names the figure,
      both values, and the change of async-snmp it suspects, and the move does not merge until the
      maintainer decides.

## Read first

- Touches: no tracked file; the reports go into the pull request.
- OPS-baseline-benchmark-on-instruction: the run on instruction and its exit codes.
- Q-1 in `docs/SPECIFICATION.md`, and `bench/analysis.py` for criterion 2 and its tolerance.
- `scripts/bench-baseline.sh`, its options `--node`, `--rust-binary`, and `--compare`, and its
  rule that a comparison holds runs of one boot.
- The proposed ADR OPS-async-snmp-from-its-release, its Consequences on the behaviour of 0.20.

## Blocked by

- docs/plan/async-snmp-from-its-release/03-copy-removed.md

## Mode

with the human

The benchmark runs only on the maintainer's instruction (OPS-baseline-benchmark-on-instruction §1),
and needs a quiet window on the hardware the maintainer chooses.

Review: shared.
