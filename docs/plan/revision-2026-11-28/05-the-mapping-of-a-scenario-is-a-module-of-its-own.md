# Ticket: The mapping of a scenario is a module of its own

## What to build

`crates/imedge-domain/src/scenario.rs` has 1,630 lines, about 1,200 outside its tests. It holds the
model of a scenario and the mapping of raw values into rows: `impl Mapping` with `rows`,
`rows_in_context`, `table_rows`, and `index_fields` runs from line 376 to 554. A reader of the model
reads the mapping too. The whole-branch SNMP review of 2026-11-27 found it (lesser 6).

The behaviour of the mapping, its `impl` and the tests that hold it, moves into a module of its own
under `crates/imedge-domain/src/scenario/`, beside `definition.rs`; the model keeps its types. The
public paths of the domain stay as they are, so no caller changes. Behaviour stays.

## Acceptance criteria

- [ ] Given the tree, when `scenario.rs` is read, then it holds no `impl Mapping` and no test of the
      mapping, and the new module holds both.
- [ ] Given the callers outside the domain, when the workspace builds, then none of them changed for
      the move.
- [ ] Given the golden stream tests and the tests of the mapping, when they run, then each passes
      with its assertions unchanged.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-domain/src/scenario.rs`, `crates/imedge-domain/src/scenario/`
- ARC-protocol-neutral-scenarios, *Decision*: source, mapping, and destination stay apart.
- Glossary: **Mapping**, **Join**, **Scenario**.

## Blocked by

- docs/plan/revision-2026-11-28/03-a-dotted-object-identifier-is-parsed-once.md

## Mode

unattended: a move that the existing suite decides and one revert undoes; it touches no peer link or
credential. A changed mapping shows in the golden stream tests. Stop and hand off when the move
needs a public path of the domain to change.
