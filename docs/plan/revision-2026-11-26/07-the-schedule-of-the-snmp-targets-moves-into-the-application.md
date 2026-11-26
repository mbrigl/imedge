# Ticket: The schedule of the SNMP targets moves into the application crate

## What to build

`crates/imedge-node/src/snmp_targets.rs` (352 lines) holds a use case in the composition root: it
implements `PollCollector`, and `SnmpTargets::run` keeps target generations, the timers of
replanning and of SNMP contexts, epoch flags that stop an old schedule, and triggered runs.
`composition.rs` (824 lines) holds `report_stats`, `report_files`, and `targets_changed` beside
the wiring. ARC-hexagonal-ports-adapters §5 gives the composition root the wiring alone. The
review of ticket 21 found the targets and the wiring without a test (S5); ticket 05's review found
wiring outside `composition::run`; the reference cycle of ticket 36
(`docs/backlog/mesh-arc-cycle-outlives-stop.md`) runs through what the root holds.

The schedule of the handed targets becomes a use case of `imedge-app`, tested with fakes of its
ports beside its code as the golden path shows; the root keeps the wiring. Behaviour stays.

## Acceptance criteria

- [ ] Given fakes of the ports, when the targets change, then the use case starts a new schedule
      only where what it polls changed, as `snmp_targets.rs` does today, and a unit test beside it
      holds that.
- [ ] Given a triggered scenario, when it runs beside the schedule, then a unit test holds that it
      keeps the target's quirks and contexts.
- [ ] Given `crates/imedge-node/src/snmp_targets.rs`, when the ticket lands, then it implements no
      port trait of `imedge-app`, and the loop of the schedule stands in `imedge-app`.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-node/src/snmp_targets.rs`, `crates/imedge-node/src/composition.rs`,
  `crates/imedge-app/src/`
- ARC-hexagonal-ports-adapters, *Decision* and *Enforcement*; the golden path of
  `docs/ARCHITECTURE.md`.

## Blocked by

- docs/plan/revision-2026-11-26/01-a-target-answer-is-typed-whole-partial-or-none.md

## Mode

unattended: tests decide it; a refactor undone by one revert, touching no peer link or credential.
A changed schedule shows in the tests of `imedge-node` and in the contract runs. Stop and hand off
when the move needs a new port that changes an adapter's behaviour.
