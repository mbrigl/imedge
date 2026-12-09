# Ticket: The import command reads a database that a Rust hub in MySQL mode wrote

## What to build

[DAT-mysql-mode-ends-with-rest §10](../../adr/DAT-mysql-mode-ends-with-rest.md) ends the MySQL mode
with one import of each hub's database into SQLite, by the import of
[DAT-central-store-own-schema §9](../../adr/DAT-central-store-own-schema.md). The source is then a
database that a Rust hub in MySQL mode wrote for months. The maintainer decided on 2026-12-07 that
this import gets a test of its own.

Verified at 4202ab3f, the backlog entry overstated the gap. One test reads such a database:
`an_import_during_the_ingest_reads_one_snapshot_and_the_edge_continues_at_its_position` of
`crates/imedge-hub/tests/import.rs` has a hub in MySQL mode ingest an edge node's stream, reads the
database through the adapter's `read`, and continues the stream in SQLite mode. What no test does:

- run `imedge-hub import`, the command, on a database that a Rust hub in MySQL mode wrote;
- hold a node that the Rust hub registered there over its hub link or by enrollment
  (`insert_node` of `crates/imedge-adapter-php-mysql/src/lib.rs`), and the hub's own rows of
  `datanode` and `daemon_info`;
- start the same hub, by its own UUID, in SQLite mode on the result and check that it holds the
  same inventory and continues each edge node's stream at its position.

This ticket adds that test. The hub in MySQL mode writes the source itself, through its own start,
a hub link of an edge node, and the ingest; no fixture writes the rows the Rust hub writes. Where
the test finds a defect of the import, the ticket fixes it, with the test as its regression test.

## Acceptance criteria

- [ ] Given a central database on which a Rust hub in MySQL mode started, registered a new edge
      node over its hub link, and ingested part of that node's stream, when `imedge-hub import`
      runs with the same hub's configuration, then it succeeds and reports what it keeps
      otherwise.
- [ ] Given that import, when the same hub starts in SQLite mode on the result, then it starts
      under its own UUID, holds the registered node with its tenant, and holds the same inventory
      records as the database held.
- [ ] Given the edge node of that stream, when it links to the hub in SQLite mode, then the hub
      continues the stream at the position the database held, and at the end of the stream the
      hub holds the same records as a hub in MySQL mode that read it to the end.
- [ ] Given the hub's own rows that the Rust hub wrote in `datanode` and `daemon_info`, when the
      import reads them, then it neither refuses them nor copies the hub's row with a tenant.

## Read first

- Touches: `crates/imedge-hub/tests/import.rs`, `crates/imedge-hub/tests/common/`, and the import
  under `crates/imedge-adapter-php-mysql/src/import/` only where the test finds a defect.
- [DAT-mysql-mode-ends-with-rest](../../adr/DAT-mysql-mode-ends-with-rest.md) and
  [DAT-central-store-own-schema](../../adr/DAT-central-store-own-schema.md), *Decision*; G-4 of the
  specification, its known difference of the Rust hub's record of its own node.
- The golden path: the import test during the ingest and `the_import_keeps_the_hub_able_to_start`
  in the same file.
- Seam: the hub's import tests against MariaDB. A test that finds no MariaDB returns early; the
  session confirms that its test ran.

## Blocked by

- docs/plan/takeover-hardening/03-the-import-keeps-the-php-hubs-own-icinga-files-apart.md

## Mode

unattended:

- Tests decide every criterion.
- The scope is one test of the import and the fixes it calls for; a wrong result costs one
  revert.
- It touches data migration, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)). It shares the
  import tests with ticket 03, so it waits for that ticket
  ([OPS-claude-code-human-merges §7](../../adr/OPS-claude-code-human-merges.md)).
- A wrong result shows as a red import test; the revert undoes it.
- Stop: when the test finds that the import loses or refuses a row the Rust hub wrote, and the fix
  needs a decision of what the import keeps that DAT-central-store-own-schema does not take, the
  session hands off with the failing test. It hands off too when MariaDB is not available in the
  Dev Container.
