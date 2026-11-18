# Ticket: Write the change streams of all nodes into the central database

## What to build

A hub running the Rust node fills the central database as a PHP hub does, faster. It reads change
streams locally and over peer links, writes them as batched upserts per table in one transaction,
keeps the order per key, and records position and error per node. Registration of nodes, the single
instance lock, and the clean-up of orphaned instances follow the PHP behaviour. Destination tables
missing from the schema never stop the stream of a node; the behaviour follows the decision taken
in the protocol ticket.

## Acceptance criteria

- [ ] Given the same streams, when a PHP hub and a Rust hub ingest them into separate databases,
      then every table holds the same rows.
- [ ] Given the benchmark, when it measures changes per second in the database, then the Rust hub
      reaches at least the baseline.
- [ ] Given a hub stopped during ingest, when it restarts, then it continues at the stored position
      without loss or duplicate.
- [ ] Given two tenants, when their nodes' streams are ingested, then each row carries its tenant.

## Read first

- Touches: `crates/imedge-adapter-sql/`, `crates/imedge-app/`, `schema/`
- [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md).
- Glossary: **Hub node**, **Change stream**, **Tenant**.

## Blocked by

- docs/plan/rust-migration/11-state-store-and-stream.md

## Mode

with the human: it touches data migration, which
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md) keeps with the human.
