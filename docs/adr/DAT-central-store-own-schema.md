# DAT-central-store-own-schema: The hub keeps the central inventory in a schema of its own on PostgreSQL or MySQL

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the inventory repository, the configuration source, their schema and migrations, and the import from the MySQL database of a PHP hub

## Context

The PHP hub keeps the central inventory, targets, credentials, and tenants in MySQL or MariaDB,
in the schema of `inventory-feature`. The Icinga Web 2 module reads that database directly
([analysis](../reference/de/analyse.md)). G-4 compares the central database of a Rust hub with
the one of a PHP hub. G-7 asks for a management interface without SQL terms. The maintainer wants
the Rust hub to run on PostgreSQL and on MySQL or MariaDB, with one schema the project owns. Each
site switches at once ([OPS-switch-site-at-once](OPS-switch-site-at-once.md)), and the Icinga
Web 2 module moves to the management port over REST before the hub switches. No client then reads
the central database directly.

## Decision

We will keep the central inventory of a Rust hub in a schema this project owns, on PostgreSQL or
MySQL as the operator chooses, and import the database of a PHP hub once at the switch.

1. The central inventory includes targets, credentials, and tenants.
2. The inventory repository and the configuration source support PostgreSQL, MySQL, and MariaDB.
3. The operator chooses the database in the configuration of the hub.
4. The supported versions are PostgreSQL 13 or later, MySQL 8.0 or later, and MariaDB 10.5 or
   later.
5. One schema serves all three databases, and it changes only through the project's migrations.
6. Each migration exists for PostgreSQL and for MySQL, and MariaDB uses the MySQL migrations.
7. The schema keeps every entity and every tenant column of the `inventory-feature` schema at the
   analysed commit.
8. An import command reads the MySQL database of a PHP hub and writes the database of the Rust hub.
9. The import never writes to the database of the PHP hub, so the rollback finds it unchanged.
10. The import encrypts each credential before it writes it.
11. The import refuses a target database that already holds inventory.
12. No client other than the hub reads or writes the central database.

**Out of scope:** high availability of the database and of the hub.

## Latitude

None.

## Alternatives considered

- **PostgreSQL only** — the maintainer's first answer; operators who run MySQL or MariaDB today
  would need a second database server.
- **MySQL with the frozen schema of the PHP project, PostgreSQL with a schema of its own** — two
  schemas to keep; the PHP schema stays a shared interface with the Icinga Web 2 module.
- **MySQL with the frozen schema only** — keeps the database shared with PHP hubs during a long
  mixed operation; the maintainer chose a short mixed operation.

## Sources / Prior art

- [sqlx](https://docs.rs/sqlx), PostgreSQL and MySQL drivers in pure Rust
- [Target architecture, sections 2 and 11](../reference/de/zielarchitektur.md)

## Consequences

- Positive: the hub owns its schema; credentials are encrypted from the import on; operators keep
  the database server they run.
- Negative / trade-offs: every migration and every query is tested against two database
  families; SQL that differs between them stays inside the repository adapter.
- Negative / trade-offs: a PHP hub and a Rust hub never share a database; the switch of the hub
  needs the import and a stop of the PHP hub.
- Negative / trade-offs: the Icinga Web 2 module must use REST before the hub switches; that work
  lies in another repository.
- Follow-ups: backup and restore of the central database in the runbook.

## Enforcement

Integration tests cite this ADR with `Verifies:`. They run against PostgreSQL and against MariaDB.
They assert:

- an imported MySQL database of a PHP hub yields the same inventory, targets, and tenants;
- every imported credential is encrypted;
- the import refuses a non-empty target database;
- the database of the PHP hub is unchanged after the import.
