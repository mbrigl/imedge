# DAT-central-store-postgresql: The hub keeps the central inventory in PostgreSQL

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the inventory repository, the configuration source, their schema and migrations, and the import from the MySQL database of a PHP hub

## Context

The PHP hub keeps the central inventory, targets, credentials, and tenants in MySQL or MariaDB,
in the schema of `inventory-feature`. The Icinga Web 2 module reads that database directly
([analysis](../reference/de/analyse.md)). G-4 compares the central database of a Rust hub with
the one of a PHP hub. G-7 asks for a management interface without SQL terms. The maintainer chose
PostgreSQL as the only database of the Rust hub. Each site switches at once
([OPS-switch-site-at-once](OPS-switch-site-at-once.md)), and the Icinga Web 2 module moves to the
management port over REST before the hub switches. No client then reads the central database
directly.

## Decision

We will keep the central inventory of a Rust hub in PostgreSQL and import the MySQL database of a
PHP hub once at the switch.

1. The central inventory includes targets, credentials, and tenants.
2. The inventory repository and the configuration source use PostgreSQL only.
3. The schema of the Rust hub is owned by this project and changes only through its migrations.
4. The schema keeps every entity and every tenant column of the `inventory-feature` schema at the
   analysed commit.
5. An import command reads the MySQL database of a PHP hub and writes the PostgreSQL database.
6. The import encrypts each credential before it writes it.
7. The import refuses a target database that already holds inventory.
8. No client other than the hub reads or writes the central database.

**Out of scope:** high availability of the database and of the hub.

## Latitude

None.

## Alternatives considered

- **MySQL with the frozen schema of the PHP project** — keeps the database shared with PHP hubs
  and the Icinga Web 2 module during a long mixed operation; the maintainer chose a short mixed
  operation and PostgreSQL.
- **MySQL and PostgreSQL side by side** — two adapters and two sets of migrations for one hub.
- **Both, MySQL first and PostgreSQL later** — the migration would build a MySQL adapter only to
  replace it.

## Sources / Prior art

- [sqlx](https://docs.rs/sqlx), PostgreSQL driver in pure Rust
- [Target architecture, sections 2 and 11](../reference/de/zielarchitektur.md)

## Consequences

- Positive: the hub owns its schema; credentials are encrypted from the import on.
- Negative / trade-offs: a PHP hub and a Rust hub never share a database; the switch of the hub
  needs the import and a stop of the PHP hub.
- Negative / trade-offs: the Icinga Web 2 module must use REST before the hub switches; that work
  lies in another repository.
- Follow-ups: backup and restore of the PostgreSQL database in the runbook.

## Enforcement

An integration test cites this ADR with `Verifies:`. It imports a MySQL database of a PHP hub.
It asserts the same inventory, targets, and tenants in PostgreSQL. It asserts that every credential
is encrypted.
A test asserts that the import refuses a non-empty target database.
