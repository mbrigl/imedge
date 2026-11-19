# DAT-central-store-own-schema: The hub keeps the central inventory in an embedded SQLite database with a schema of its own

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the SQLite adapter of the inventory repository and the configuration source, its schema and migrations, and the import from the MySQL database of a PHP hub

## Context

The PHP hub keeps the central inventory, targets, credentials, and tenants in MySQL or MariaDB,
in the schema of `inventory-feature`. The Icinga Web 2 module reads and writes that database
directly ([target architecture](../reference/de/zielarchitektur.md)). The PHP hub has no high
availability: a lock in the database keeps a second instance from running. G-4 compares the
central database of a Rust hub with the one of a PHP hub. G-7 asks for a management interface
without SQL terms.

The hub becomes Rust in step 2 of the migration, after every edge node runs Rust
([API-mixed-operation-compatible](API-mixed-operation-compatible.md)). An installation without
Icinga Web 2 has no client of the central database but the hub, and one hub serves an installation.
An installation with Icinga Web 2 runs the hub on the PHP hub's MySQL database instead
([DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md)). A database server adds a
service to every installation without serving a second client. The mission asks for fewer moving
parts. Q-6 sizes the database at about 200,000 targets and 1,000 changes per second, all written by
the one hub.

## Decision

We will keep the central inventory of a Rust hub by default in an SQLite database embedded in the
hub, with a schema this project owns, and import the database of a PHP hub once at the switch in
step 2.

1. The central inventory includes targets, credentials, and tenants.
2. The hub opens one SQLite database file in its state directory.
3. Only the hub process opens the file, and only the service user may read it.
4. The hub runs SQLite in WAL mode with one writing connection and a pool of reading connections.
5. The hub writes changes in batched transactions.
6. The schema changes only through the project's migrations.
7. The schema keeps every entity and every tenant column of the `inventory-feature` schema at the
   analysed commit.
8. A backup command writes a consistent copy of the database while the hub runs.
9. An import command reads the MySQL database of a PHP hub and writes the SQLite database.
10. The import never writes to the database of the PHP hub, so the rollback finds it unchanged.
11. The import encrypts each credential before it writes it.
12. The import refuses a target database that already holds inventory.
13. The repository keeps its SQL portable to PostgreSQL where SQLite allows it.

**Out of scope:** high availability of the hub, and the optional MySQL mode, which
[DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md) decides.

## Latitude

None.

## Alternatives considered

- **PostgreSQL** — a server for one client; the maintainer's first answer before SQLite was
  weighed.
- **PostgreSQL and MySQL side by side** — every migration and query twice; the maintainer's second
  answer before SQLite was weighed.
- **MySQL with the frozen schema of the PHP project as the only store** — every installation
  would need a database server; it is the optional mode of
  [DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md) instead.
- **redb, as on the edge nodes** — pure Rust, but without SQL; filters, joins, and searches of the
  REST interface would be built by hand.
- **A pure Rust SQLite, such as Turso** — not yet ready for production.

## Sources / Prior art

- [SQLite, appropriate uses](https://www.sqlite.org/whentouse.html),
  [write-ahead logging](https://www.sqlite.org/wal.html),
  [backup API](https://www.sqlite.org/backup.html)
- [sqlx](https://docs.rs/sqlx), SQLite with the bundled source, MySQL driver in pure Rust for the
  import
- [Target architecture, sections 2 and 11](../reference/de/zielarchitektur.md)

## Consequences

- Positive: no database server per installation; backup is one command; an all-in-one node needs
  no further service.
- Positive: the hub owns its schema; credentials are encrypted from the import on.
- Negative / trade-offs: SQLite compiles C into the binary, as
  [SEC-no-system-libraries](SEC-no-system-libraries.md) now allows.
- Negative / trade-offs: high availability later needs replication of the file or a second adapter
  for a database server.
- Negative / trade-offs: operators cannot query the database with SQL from another host.
- Negative / trade-offs: Icinga Web 2 cannot read an SQLite database; an installation with Icinga
  Web 2 runs the MySQL mode.
- Follow-ups: the size of the schema, since not every entity of the PHP schema serves collection.

## Enforcement

Integration tests cite this ADR with `Verifies:`. They assert:

- an imported MySQL database of a PHP hub yields the same inventory, targets, and tenants;
- every imported credential is encrypted;
- the import refuses a non-empty target database;
- the database of the PHP hub is unchanged after the import;
- a backup taken while the hub writes opens and holds the same inventory;
- the database file is readable by the service user only.
