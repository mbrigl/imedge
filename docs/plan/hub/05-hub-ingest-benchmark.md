# Ticket: Measure the hub's changes per second against the PHP baseline

## What to build

An operator knows that one Rust hub in SQLite mode stores at least as many changes per second in
the central database as the PHP hub on the same hardware (Q-1), and that it serves 100 edge nodes at
1,000 changes per second (Q-6).

The baseline benchmark measures the figure `central_db_changes_per_s`, *changes per second in the
central database*, for the PHP hub: it pushes a backlog of changes through the ingest and times how
fast the database takes them. On 2026-11-29 it measured 19,169 changes per second. This ticket gives
the harness a hub mode for the Rust hub under the same rules: the same backlog, a PHP run and a Rust
run back to back in one quiet window, compared by `baseline.py versus`. The Rust hub runs as it
ships: its writing connection with `synchronous=FULL` and its batched commits
(DAT-central-store-own-schema §19), so the figure includes the sync of each commit. The backlog
reaches the Rust hub as change streams over the hub link. A load generator in Rust, built on
`imedge-link`, plays the change sources: each speaks the edge node's side of the hub link. The
Python harness starts it and reads its figures, so the harness speaks no TLS, Protocol Buffers, or
HPKE itself.

A load of 100 edge nodes, each a change source of the harness, measures Q-6. Its bounds copy how
`bench/baseline.py` judges the metric store of an edge node: a step counts as saturated once the
store lags more than 10 s behind its stream (about line 1266), and the harness drains a backlog
until the lag is 2 s or less (about line 1205). A hub whose positions lag more than 10 s at 1,000
changes per second does not hold the load; one that cannot drain within a minute holds it only by a
growing backlog. The MySQL mode is measured by the same harness in
`docs/plan/hub/17-change-streams-into-mysql.md`.

## Acceptance criteria

- [ ] Given the harness with the Rust hub in SQLite mode, when it measures changes per second in
      the central database back to back with the PHP hub in one quiet window, then the Rust hub
      reaches at least the PHP figure, by the comparison rules of 2026-11-21, and the maintainer
      judges the figure.
- [ ] Given the Rust run, when its settings are recorded with its figure, then they show the
      writing connection with `synchronous=FULL`.
- [ ] Given 100 change sources of the harness, each a registered node, when they push 1,000 changes
      per second in total for ten minutes, then no node's stored position lags more than 10 s
      behind the newest change it pushed.
- [ ] Given that load, when it stops, then every node's lag falls to 2 s or less within 60 s.
- [ ] Given the self-test of the analysis, when it runs, then it decides the new figures from
      recorded runs.

## Read first

- Touches: `bench/baseline.py`, `bench/analysis.py`, `bench/test_analysis.py`,
  `scripts/bench-baseline.sh`, the crate of the load generator (new), `crates/imedge-hub/` (only
  where the harness needs a setting),
  `docs/ARCHITECTURE.md` (*Baseline benchmark*)
- Q-1 and Q-6 of `docs/SPECIFICATION.md`; DAT-central-store-own-schema §17 and §19.
- `docs/ARCHITECTURE.md`, *Baseline benchmark*, the two rules of the comparison.
- Glossary: **Baseline**, **Change stream**.
- The golden path: `measure_ingest` of `bench/baseline.py`, and the mode `--node rust` beside it.
- The seam: the self-test of `bench/analysis.py`; the measurement itself is a run of the harness.

## Blocked by

- docs/plan/hub/04-change-streams-over-the-hub-link.md

## Mode

with the human: the figure that decides Q-1 needs the maintainer's quiet window on the hardware of
the baseline, and a figure below the PHP hub's is a decision for the maintainer, not a retry.
