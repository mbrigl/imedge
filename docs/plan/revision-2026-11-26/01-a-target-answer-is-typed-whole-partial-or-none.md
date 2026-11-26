# Ticket: A target's answer is typed as whole, partial, or none, in one place

## What to build

Whether a poll got a target's whole answer is decided in several places with no type of its own:
`plan.rs` of `imedge-app` (a probe that timed out counted as answered, review of ticket 26),
`metric_files.rs` (one failed report switched off the others, review of ticket 31), and
`snmp_collect.rs` with `Inventory::answered`, the state store's `delete_unconfirmed`, and the
collectors' `poll_answered` (a timed-out SNMP context and a cut walk counted as whole, the rework
of ticket 37, f999e57). The concept is spread over the application, the collectors, the store, and
the composition root (smell: a concept spread over several files). Each spread copy met the same
mistake: absence taken for an answer.

The application crate gains one type for the outcome of a poll of a target, whole, partial, or
none, with one rule for joining the outcome of its parts (contexts, columns, walks, stores). The
SNMP poll collector, the planning of targets, `Inventory`, and `MetricFileRecords` report and read
it instead of booleans or defaults. Behaviour stays as it is after ticket 37; the change makes
the rule one function that tests pin.

## Acceptance criteria

- [ ] Given a target with two SNMP contexts of which one times out, when its scenario is polled,
      then its outcome is partial and no unconfirmed record of it is deleted.
- [ ] Given a walk cut by the row limit or by a binding that does not advance, when it is polled,
      then its outcome is partial.
- [ ] Given a probe that timed out, when a target is planned, then the probe counts as no answer.
- [ ] Given every part of a target answered, when its outcome is joined, then it is whole, and a
      unit test pins the join for whole, partial, and none on each side.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no existing test is
      weakened.

## Read first

- Touches: `crates/imedge-app/src/snmp_collect.rs`, `crates/imedge-app/src/plan.rs`,
  `crates/imedge-app/src/inventory.rs`, `crates/imedge-app/src/metric_files.rs`,
  `crates/imedge-app/src/ports.rs`, `crates/imedge-node/src/snmp_targets.rs`
- `docs/CONVENTIONS.md`: "Absence is no answer".
- `.scratch/rust-migration-37-hub-rows-resynced.md` if it still exists: the review findings.

## Blocked by

- None (can start immediately)

## Mode

unattended: tests decide each criterion; the scope is the application crate and the node's
target serving, and a wrong result costs one revert; it touches no peer link, certificate, or
credential, and fits the cap of OPS-claude-code-human-merges. A wrong result shows as a red test
of ticket 37's suite (`hub_rows_resynced`, `snmp_collect`). Stop and hand off when the type needs
a change of a port trait that an adapter outside SNMP must implement differently.
