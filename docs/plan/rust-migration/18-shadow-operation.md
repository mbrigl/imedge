# Ticket: Build the tools for shadow operation

## What to build

Step 2 of the migration: the hub, after every edge node runs Rust.

An operator runs the PHP hub and a Rust hub side by side, both fed by the same Rust edge nodes, and
receives a daily comparison. The comparison command of the edge shadow operation is the base to
extend. In MySQL mode the Rust hub writes a second database with the same schema, and the comparison
reads both table by table. A comparison command reads the MySQL database of the PHP hub and the
database of the Rust hub entity by entity and two sets of RRD files over a period, with a
configurable tolerance, and reports differences grouped by target, table, and column as Markdown and
JSON. A runbook in the README says how to set up, check, and stop the shadow operation. Running it
is the operator's work.

## Acceptance criteria

- [ ] Given test data with planted differences, when the comparison runs, then it reports each of
      them.
- [ ] Given a PHP hub and a Rust hub in MySQL mode on two databases of the same schema, fed by the
      same change streams, when the comparison runs, then it reports no difference.
- [ ] Given the runbook, when it is followed in the test environment, then the shadow operation runs
      without a question back.

## Read first

- Touches: `crates/imedge-compare/`, `README.md`
- Glossary: **Shadow operation**.

## Blocked by

- docs/plan/rust-migration/17-rest-v1.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): it
builds the tools only. Running the shadow operation of the hubs is the operator's work after
the run.
