# Ticket: The switch of the hub and its migration of a PHP node run their steps behind ports

## What to build

`imedge-hub switch` runs the steps of the switch of the hub through `bash -c` (`run` in
`crates/imedge-hub/src/switch.rs`, near line 326), systemd's commands by default. `imedge-hub
migrate-php` runs the edge's program `imedge import-php --beside-hub` itself
(`crates/imedge-hub/src/migrate_php.rs`, near line 107). Both lie in the hub's composition crate,
with the order of the steps, the undo, and the refusals.

Ticket 22 of the hub needed two rounds of review for refusals after a side effect, each in this
logic:

- the switch answered "nothing changed" after it had disabled the PHP hub's unit;
- a failure past the stop of the PHP hub left both hubs down;
- `undo.swapped` was set too late (review 2).

The accepted [ARC-composition-roots-only-wire](../../adr/ARC-composition-roots-only-wire.md)
decides that a composition root holds no use case and starts no process outside its tests. This
ticket moves the switch and the migration:

- the switch becomes a use case of `imedge-app`: its steps, the undo of each, and its refusals,
  tested with fakes of its ports;
- the start, stop, enabling, and disabling of a service become a port of service control.
  `imedge-adapter-systemd` implements it, and an adapter that runs the operator's commands
  implements it where the operator names them;
- the run of the edge's program by `migrate-php` goes behind a port, so the hub's crate keeps its
  independence from the edge's crate;
- a test of `crates/imedge-node/tests/architecture.rs` reads the sources of both composition
  crates and fails on `std::process::Command` outside a `#[cfg(test)]` module, citing
  ARC-composition-roots-only-wire with `Verifies:`.

The list of each step's failure and what it leaves, which the convention "A command of several
steps says what each failure leaves" asks for, stands in the use case's module documentation
before its code. The behaviour stays as it is: `tests/switch.rs` and
`crates/imedge-contract-tests/switch-hub.py` pin it.

## Acceptance criteria

- [ ] Given the tree after the change, when the composition crates are searched, then neither
      holds a `std::process::Command` outside a `#[cfg(test)]` module.
- [ ] Given a composition crate that starts a process outside its tests, when the architecture
      test runs, then it fails and names the file.
- [ ] Given the use case of the switch and a fake of service control that fails at each step in
      turn, when the switch runs, then each failure leaves what the module's list says, and a
      refusal after a side effect undoes it or names it.
- [ ] Given the suite before the change, when it runs after the change, then `tests/switch.rs`
      and the migration's tests pass with no test removed or weakened, and
      `scripts/check-all.sh` is green.

## Read first

- Touches: `crates/imedge-hub/src/switch.rs`, `crates/imedge-hub/src/migrate_php.rs`,
  `crates/imedge-hub/tests/switch.rs`, `crates/imedge-app/src/`,
  `crates/imedge-adapter-systemd/src/`, `crates/imedge-node/tests/architecture.rs`,
  `docs/ARCHITECTURE.md`. The maintainer accepted ARC-composition-roots-only-wire on 2026-12-07
  (hub decisions, item 40), and its acceptance moved the citations of
  ARC-hexagonal-ports-adapters; until this ticket and ticket 01 land, the switch, the comparison,
  and the migration of `imedge-hub` break its clause 9.
- [ARC-composition-roots-only-wire](../../adr/ARC-composition-roots-only-wire.md): read it whole.
- `docs/CONVENTIONS.md`: "A command of several steps says what each failure leaves".
- The README's runbook of the switch of the hub and its rollback.

## Blocked by

- docs/plan/revision-2026-12-07/01-the-comparison-of-the-hubs-is-a-use-case-behind-ports.md

## Mode

unattended: the ADR it implements is accepted.
