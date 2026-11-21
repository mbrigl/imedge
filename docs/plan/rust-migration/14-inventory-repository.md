# Ticket: Import a PHP hub into the embedded SQLite database and write the change streams into it

## What to build

Step 2 of the migration: the hub, after every edge node runs Rust.

An operator imports the MySQL database of a PHP hub into the SQLite database embedded in a Rust hub
with one command, credentials encrypted on the way, and backs that database up while the hub runs.
The hub then fills its database as a PHP hub does, faster. It reads change streams locally and over
peer links, writes them as batched upserts per table in one transaction, keeps the order per key,
and records position and error per node. Registration of nodes, the single instance lock, and the
clean-up of orphaned instances follow the PHP behaviour. Destination tables missing from the schema
never stop the stream of a node; the behaviour follows the decision taken in the protocol ticket.

## Acceptance criteria

- [ ] Given a MySQL database of a PHP hub, when it is imported, then the SQLite database holds
      the same inventory records, targets, and tenants, and no credential in plain text.
- [ ] Given a target database that holds inventory, when the import runs, then it refuses.
- [ ] Given an import, when it has finished, then the database of the PHP hub is unchanged.
- [ ] Given a hub writing changes, when the backup command runs, then the copy opens and holds a
      consistent inventory.
- [ ] Given the database file, when its permissions are read, then only the service user may read
      it.
- [ ] Given SQLite in the build, when the build script runs, then `cargo tree -i cc` lists only
      `ring` and `libsqlite3-sys`, and the release binaries stay static.
- [ ] Given an imported database and the same streams, when a PHP hub and a Rust hub ingest them,
      then both databases hold the same inventory records.
- [ ] Given the benchmark, when it measures changes per second in the database, then the Rust hub
      reaches at least the baseline.
      The comparison uses the same harness rules and holds end-to-end latency as informative,
      by the maintainer's decision of 2026-11-21.
- [ ] Given a hub stopped during ingest, when it restarts, then it continues at the stored position
      without loss or duplicate.
- [ ] Given two tenants, when their nodes' streams are ingested, then each row carries its tenant.

The repository port is shaped so that the MySQL mode of the next ticket implements it a second
time; the ingest of change streams belongs to the application crate and serves both stores.

## Read first

- Touches: `crates/imedge-adapter-sql/`, `crates/imedge-app/`, `crates/imedge-node/`, `schema/`,
  `scripts/check-build.sh`, `deny.toml`
- [DAT-central-store-own-schema](../../adr/DAT-central-store-own-schema.md),
  [SEC-no-system-libraries](../../adr/SEC-no-system-libraries.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md).
- Glossary: **Hub node**, **Change stream**, **Tenant**.

## Blocked by

- docs/plan/rust-migration/21-edge-shadow-and-rollout.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the import against the threats of the specification.
