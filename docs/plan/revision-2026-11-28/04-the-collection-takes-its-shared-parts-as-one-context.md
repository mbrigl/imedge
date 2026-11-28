# Ticket: The collection takes its shared parts as one context

## What to build

`poll_targets`, `run_scenarios_keeping`, and `run_job` of `crates/imedge-app/src/collect.rs` each
take seven parameters, clippy's limit of `too_many_arguments`, so one more fails the lint. Most are
the same in all three: the metric store, the event sink, the inventory, the stop flag, and the event
state. The whole-branch SNMP review of 2026-11-27 found it (lesser 7).

The parts every run of the collection shares travel as one value of the application crate, and the
three functions take it with what differs per call. Callers in the application, the composition
root, and the tests pass it. Behaviour stays.

## Acceptance criteria

- [ ] Given the tree, when `cargo clippy --workspace --all-targets -- -D warnings` runs, then it
      passes with `too-many-arguments-threshold` set in `clippy.toml` below clippy's default of 7,
      at the lowest value the workspace passes once the three functions take the context, and no
      function of the workspace carries an `#[allow(clippy::too_many_arguments)]`.
- [ ] Given the three functions after the change, when their signatures are read, then each takes at
      most five parameters, and the hand-off names the threshold set and each other function that
      keeps it from going lower.
- [ ] Given the tests of `collect.rs`, `snmp_targets.rs`, and `crates/imedge-node/tests/`, when they
      run after the change, then each passes with its assertions unchanged.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-app/src/collect.rs`, `crates/imedge-app/src/snmp_targets.rs`,
  `crates/imedge-node/src/composition.rs`, `crates/imedge-node/tests/`, `clippy.toml`
- ARC-hexagonal-ports-adapters, *Decision*: the value holds ports and state, no adapter.
- The golden path of `docs/ARCHITECTURE.md` for the use cases of the collection.

## Blocked by

- docs/plan/revision-2026-11-28/01-the-lock-that-ignores-poisoning-is-written-once.md

## Mode

unattended: a refactor that the existing suite and clippy decide, and one revert undoes; it touches
no peer link or credential. A changed collection shows in the tests of the collection and of the
node. Stop and hand off when the value needs a lifetime or a lock that changes when a measurement is
stored.
