# Ticket: Every record type has a table of the PHP hub or is withheld by name

## What to build

A record type that no table of the PHP hub holds must be withheld from the hub, since one entry it
cannot write stops the node's whole change stream. `tests/withheld.rs` of the PHP-hub adapter pins
the withheld types one by one. Tickets 25 and 29 had to add their types to it, and the review of
ticket 34 found `chassis_component` not pinned (S1). A test decides it, so it becomes one.

A structural test reads every record type the scenario definitions under `scenarios/` and the
domain yield and fails on one that `translation.toml` maps to no table and `tests/withheld.rs`
does not name.

## Acceptance criteria

- [ ] Given a scenario that yields a new record type, which neither the translation nor the
      withheld list names, when the test runs, then it fails and names the type.
- [ ] Given today's scenarios, when the test runs, then it passes.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes.

## Read first

- Touches: `crates/imedge-adapter-php-hub/tests/withheld.rs`,
  `crates/imedge-adapter-php-hub/src/translation.toml`, `crates/imedge-domain/src/scenario.rs`
- ARC-php-hub-rows-in-adapter, *Decision*; `docs/CONVENTIONS.md`: "PHP-hub work in commits of its
  own".

## Blocked by

- None (can start immediately)

## Mode

unattended: the test decides it; a test only, undone by one revert. A record type reported that a
table holds is a wrong result. Stop and hand off when the domain offers no way to list the record
types of a scenario without a new public interface beyond the tests.
