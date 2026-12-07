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

The proposed [ARC-composition-roots-only-wire](../../adr/ARC-composition-roots-only-wire.md)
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
- [ ] Given the ADR accepted, when the status lines flip, then every `Verifies:` marker and
      citation of ARC-hexagonal-ports-adapters names ARC-composition-roots-only-wire with its
      clause, the index row of the old ADR moves to *Superseded and rejected*, and
      `scripts/check-traceability.sh` and `scripts/check-all.sh` are green.

## Read first

- Touches: `crates/imedge-hub/src/switch.rs`, `crates/imedge-hub/src/migrate_php.rs`,
  `crates/imedge-hub/tests/switch.rs`, `crates/imedge-app/src/`,
  `crates/imedge-adapter-systemd/src/`, `crates/imedge-node/tests/architecture.rs`,
  `docs/ARCHITECTURE.md`, `docs/adr/ARC-composition-roots-only-wire.md` and its index row (the
  status flip, once the maintainer has accepted it), and with the flip each citation of
  ARC-hexagonal-ports-adapters:
  - the 14 `Verifies:` markers in `crates/imedge-app/src/run.rs`,
    `crates/imedge-app/src/snmp_targets.rs`, `crates/imedge-node/src/snmp_targets.rs`,
    `crates/imedge-node/tests/architecture.rs`, and `crates/imedge-node/tests/service.rs`, which
    `scripts/check-traceability.sh` fails once the ADR is superseded;
  - the comments of `crates/imedge-domain/src/lib.rs`, `crates/imedge-app/src/lib.rs`,
    `crates/imedge-app/src/ports.rs`, `crates/imedge-node/src/lib.rs`,
    `crates/imedge-node/src/composition.rs`, `crates/imedge-adapter-systemd/src/lib.rs`, and the
    `Cargo.toml` of the workspace, `imedge-adapter-pki`, `imedge-adapter-hub-link`,
    `imedge-adapter-node-link`, and `imedge-hub-load`;
  - `docs/CONVENTIONS.md` (*Pure utility crates*), `docs/ARCHITECTURE.md` (the *Context* and the
    building blocks), `CONTRIBUTING.md` (the layout), `docs/plan/rust-migration/spec.md`, and the
    index rows of both ADRs in `docs/adr/README.md`; the ADRs that cite the old ADR keep their
    text
- [ARC-composition-roots-only-wire](../../adr/ARC-composition-roots-only-wire.md), proposed: read
  it whole.
- `docs/CONVENTIONS.md`: "A command of several steps says what each failure leaves".
- The README's runbook of the switch of the hub and its rollback.

## Blocked by

- docs/plan/revision-2026-12-07/01-the-comparison-of-the-hubs-is-a-use-case-behind-ports.md

## Mode

with the human: the ticket implements a proposed ADR, which the maintainer reviews first, and it
lands the test that would flip the ADR to accepted. The maintainer flips the status line of the
ADR and of ARC-hexagonal-ports-adapters (NUC-decisions-are-proposed-then-accepted §5), and the
citations of the old ADR move in the same change.
