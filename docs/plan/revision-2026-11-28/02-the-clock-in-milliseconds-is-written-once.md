# Ticket: The clock in milliseconds is written once

## What to build

`now_ms`, the milliseconds since the Unix epoch, is written out in `imedge-app` (`discovery.rs`),
`imedge-adapter-snmp` (`discovery.rs`), and `imedge-adapter-store` (`lib.rs`), and twice more in
tests (`crates/imedge-adapter-store/tests/store.rs`, `crates/imedge-node/tests/migrate_php.rs`).
Each copy decides alone what a clock before 1970 gives. The whole-branch SNMP and store reviews of
2026-11-27 found it (SNMP lesser 5, store lesser 5).

The clock in milliseconds is written once in `imedge-app`, with one stated answer for a clock before
1970, and the production copies call it. Every crate that holds a copy depends on `imedge-app`
already, and the application crate reads the clock already (`since_epoch` of
`crates/imedge-app/src/collect.rs`). A test may keep a copy only where it reads the clock as a
consumer of the crate under test would. Behaviour stays.

## Acceptance criteria

- [ ] Given the tree, when `git grep -n 'fn now_ms' -- 'crates/*/src'` runs, then it finds one
      definition.
- [ ] Given a clock before the Unix epoch, when the function is asked, then a unit test holds the
      answer its documentation states.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-app/src/lib.rs`, `crates/imedge-app/src/discovery.rs`,
  `crates/imedge-adapter-snmp/src/discovery.rs`, `crates/imedge-adapter-store/src/lib.rs`,
  `crates/imedge-adapter-store/tests/store.rs`, `crates/imedge-node/tests/migrate_php.rs`
- ARC-hexagonal-ports-adapters, *Decision*: the domain and the application perform no I/O, so a
  clock they read comes in from outside or is the one pure exception the ticket argues.

## Blocked by

- docs/plan/revision-2026-11-28/01-the-lock-that-ignores-poisoning-is-written-once.md

## Mode

unattended: a refactor that the existing suite decides and one revert undoes. A changed clock shows
in the tests of discovery and the stream. Stop and hand off when the clock has to become a port of
its own.
