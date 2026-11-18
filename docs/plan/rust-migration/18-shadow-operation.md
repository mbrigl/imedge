# Ticket: Build the tools for shadow operation

## What to build

An operator runs a PHP node and a Rust node side by side at a pilot site and receives a daily
comparison. A comparison command reads the MySQL database of the PHP hub and the PostgreSQL database
of the Rust hub entity by entity and two sets of RRD files over a period, with a configurable
tolerance, and reports differences grouped by target, table, and column as Markdown and JSON. A
runbook in the README says how to set up, check, and stop the shadow operation. Running it is the
operator's work.

## Acceptance criteria

- [ ] Given test data with planted differences, when the comparison runs, then it reports each of
      them.
- [ ] Given the runbook, when it is followed in the test environment, then the shadow operation runs
      without a question back.

## Read first

- Touches: `crates/imedge-compare/`, `README.md`
- Glossary: **Shadow operation**.

## Blocked by

- docs/plan/rust-migration/17-rest-v1.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): it
builds the tools only. Running the shadow operation at the pilot site is the operator's work after
the run.
