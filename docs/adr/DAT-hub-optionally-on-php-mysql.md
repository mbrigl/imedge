# DAT-hub-optionally-on-php-mysql: The hub optionally runs on the PHP hub's MySQL database

- **Status:** 🟡 proposed
- **Date:** 2026-11-19
- **Deciders:** Project maintainer
- **Applies to:** the MySQL adapter of the inventory repository and the configuration source, the store setting of the hub, and the switch of the hub in MySQL mode

## Context

The Icinga Web 2 module reads and writes the central MySQL or MariaDB database of the PHP hub
directly, in the schema of `inventory-feature`
([target architecture](../reference/de/zielarchitektur.md)). The maintainer decided that Icinga
Web 2 stays on that direct access, in step 2 of the migration and afterwards; a switch of the
module to REST is not planned. The Rust hub keeps its central inventory in an embedded SQLite
database by default ([DAT-central-store-own-schema](DAT-central-store-own-schema.md)), which
Icinga Web 2 cannot read. An installation with Icinga Web 2 therefore needs a Rust hub that works
on the database the module uses. G-4 compares the central database of a Rust hub with the one of a
PHP hub.

## Decision

We will let the Rust hub run, as an option, on the MySQL or MariaDB database of the PHP hub with
the `inventory-feature` schema unchanged.

1. A setting of the hub chooses the store: SQLite, the default, or MySQL.
2. In MySQL mode the hub reads and writes the tables and columns of the `inventory-feature` schema
   at the analysed commit as the PHP hub does, so that Icinga Web 2 keeps working.
3. In MySQL mode that schema is a shared interface with Icinga Web 2; it changes only through the
   migrations of `inventory-feature`.
4. In MySQL mode the hub needs no import: it takes over the database of the PHP hub as it is.
5. In MySQL mode the hub keeps the single instance lock of the PHP hub, so that a PHP hub and a
   Rust hub never write the same database at once.
6. In MySQL mode a rollback stops the Rust hub and starts the PHP hub on the same database.
7. The hub reaches MySQL through the client that
   [OPS-crates-chosen-per-port](OPS-crates-chosen-per-port.md) chooses, without a system library.

**Out of scope:** the SQLite mode, which
[DAT-central-store-own-schema](DAT-central-store-own-schema.md) decides; encryption of the
credential columns, which Icinga Web 2 writes in plain text today.

## Latitude

None.

## Alternatives considered

- **SQLite only** — Icinga Web 2 would need REST, which the maintainer ruled out.
- **MySQL only** — every installation then needs a database server, also one without Icinga
  Web 2.
- **A copy of the SQLite inventory into MySQL for Icinga Web 2** — two stores to keep in step, and
  the module's writes would need a way back.

## Sources / Prior art

- `inventory-feature` at the analysed commit: `schema/` and its migrations
- `icingaweb2-module-imedge`: `library/Imedge/Db/DbFactory.php`, the forms that store objects, and
  `application/clicommands/DiscoveryCommand.php`
- [Target architecture, section 11](../reference/de/zielarchitektur.md)

## Consequences

- Positive: Icinga Web 2 keeps working unchanged, before and after the hub switches.
- Positive: the hub switch and its rollback are a stop and a start on the same database.
- Negative / trade-offs: the repository is built twice, once for SQLite and once for MySQL.
- Negative / trade-offs: in MySQL mode the credentials stay in plain text in the central
  database, as Icinga Web 2 writes them.
- Negative / trade-offs: in MySQL mode the hub follows the upstream schema and its quirks; code
  that depends on it names `inventory-feature` as its source, as
  [`docs/CONVENTIONS.md`](../CONVENTIONS.md) says; that repository is MIT-licensed (the
  maintainer, 2026-11-29).
- Follow-ups: protected credential columns, should the upstream schema offer them.

## Enforcement

Integration tests against MariaDB in the Dev Container cite this ADR with `Verifies:`. They
assert:

- in MySQL mode, the Rust hub writes the same rows as the PHP hub for the same change streams;
- the reads and writes of the Icinga Web 2 module work against a database the Rust hub serves;
- a second hub instance on the same database is refused;
- a rollback starts the PHP hub on the same database without loss.
