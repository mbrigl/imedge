# Ticket: Import a PHP hub into PostgreSQL and write the change streams of all nodes into it

## What to build

An operator imports the MySQL database of a PHP hub into the PostgreSQL database of a Rust hub
with one command, credentials encrypted on the way. The hub then fills its database as a PHP hub
does, faster. It reads change
streams locally and over peer links, writes them as batched upserts per table in one transaction,
keeps the order per key, and records position and error per node. Registration of nodes, the single
instance lock, and the clean-up of orphaned instances follow the PHP behaviour. Destination tables
missing from the schema never stop the stream of a node; the behaviour follows the decision taken
in the protocol ticket.

## Acceptance criteria

- [ ] Given a MySQL database of a PHP hub, when it is imported, then PostgreSQL holds the same
      inventory records, targets, and tenants, and no credential in plain text.
- [ ] Given a PostgreSQL database that holds inventory, when the import runs, then it refuses.
- [ ] Given an imported database and the same streams, when a PHP hub and a Rust hub ingest them,
      then both databases hold the same inventory records.
- [ ] Given the benchmark, when it measures changes per second in the database, then the Rust hub
      reaches at least the baseline.
- [ ] Given a hub stopped during ingest, when it restarts, then it continues at the stored position
      without loss or duplicate.
- [ ] Given two tenants, when their nodes' streams are ingested, then each row carries its tenant.

## Read first

- Touches: `crates/imedge-adapter-sql/`, `crates/imedge-app/`, `crates/imedge-node/`, `schema/`
- [DAT-central-store-postgresql](../../adr/DAT-central-store-postgresql.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md).
- Glossary: **Hub node**, **Change stream**, **Tenant**.

## Blocked by

- docs/plan/rust-migration/11-state-store-and-stream.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the import against the threats of the specification.
