# DAT-hub-optionally-on-php-mysql: The hub optionally runs on the PHP hub's MySQL database

- **Status:** ⚪ superseded by [DAT-mysql-mode-ends-with-rest](DAT-mysql-mode-ends-with-rest.md)
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the MySQL adapter of the inventory repository and the configuration source, the store setting of the hub, and the switch of the hub in MySQL mode

## Context

The Icinga Web 2 module reads and writes the central MySQL or MariaDB database of the PHP hub
directly, in the schema of `inventory-feature`
([target architecture](../reference/de/zielarchitektur.md)). The Rust hub keeps its central
inventory by default in a store of its own
([DAT-central-store-own-schema](DAT-central-store-own-schema.md)), which Icinga Web 2 cannot read.
On 2026-11-30 the maintainer decided that the default hub does not depend on Icinga Web 2, and
that the module later moves to the hub's generic interface
([API-versioned-rest-management](API-versioned-rest-management.md)). Until then an installation
with today's Icinga Web 2 needs a Rust hub that works on the database the module uses. The
maintainer also decided that this mode is compiled in only on explicit request, by a Cargo
feature. G-4 compares the central database of a Rust hub with the one of a PHP hub.

## Decision

We will let the Rust hub run, as an option, on the MySQL or MariaDB database of the PHP hub with
the `inventory-feature` schema unchanged.

1. A Cargo feature of the hub's composition crate compiles the MySQL mode in. The feature is off
   by default, and a build without it holds no MySQL adapter and no MySQL client.
2. A setting of the hub chooses the store: the hub's own store, the default, or MySQL. A hub built
   without the feature must refuse the setting MySQL with a message that names the feature.
3. In MySQL mode the hub reads and writes the tables and columns of the `inventory-feature` schema
   at the analysed commit as the PHP hub does. Icinga Web 2 thus keeps working.
4. In MySQL mode that schema is a shared interface with Icinga Web 2; it changes only through the
   migrations of `inventory-feature`.
5. In MySQL mode the hub needs no import: it takes over the database of the PHP hub as it is.
6. In MySQL mode the Rust hub must keep the single instance lock of the PHP hub.
   - The Rust hub must refuse to start while another hub's record in the table of instances is
     fresh, a PHP hub's included.
   - The PHP hub of the analysed commit checks nothing, so the switch must stop the PHP hub
     before it starts the Rust hub.
7. In MySQL mode a rollback stops the Rust hub and starts the PHP hub on the same database.
8. The hub reaches MySQL through the client that
   [OPS-crates-chosen-per-port](OPS-crates-chosen-per-port.md) chooses, without a system library.

**Out of scope:** the hub's own store, which
[DAT-central-store-own-schema](DAT-central-store-own-schema.md) decides; encryption of the
credential columns, which Icinga Web 2 writes in plain text today.

## Latitude

None.

## Alternatives considered

- **The hub's own store only** — today's Icinga Web 2 module stops working until it moves to the
  generic interface, which a later plan builds.
- **MySQL only** — every installation then needs a database server, also one without Icinga
  Web 2.
- **The MySQL mode in every build, chosen by a setting** — the first draft of this ADR. The
  maintainer chose a Cargo feature, so that the default hub carries no MySQL code.
- **A copy of the hub's own inventory into MySQL for Icinga Web 2** — two stores to keep in step,
  and the module's writes would need a way back.

## Sources / Prior art

- `inventory-feature` at the analysed commit: `schema/` and its migrations
- `icingaweb2-module-imedge`: `library/Imedge/Db/DbFactory.php`, the forms that store objects, and
  `application/clicommands/DiscoveryCommand.php`
- [Target architecture, section 11](../reference/de/zielarchitektur.md)

## Consequences

- Positive: Icinga Web 2 keeps working unchanged, before and after the hub switches.
- Positive: the hub switch and its rollback are a stop and a start on the same database.
- Positive: the default build carries no MySQL client and no code of the PHP schema.
- Negative / trade-offs: the repository is built twice, once for the hub's own store and once for
  MySQL.
- Negative / trade-offs: the build script must build and test the hub with and without the
  feature.
- Negative / trade-offs: in MySQL mode the credentials stay in plain text in the central
  database, as Icinga Web 2 writes them.
- Negative / trade-offs: in MySQL mode the hub follows the upstream schema and its quirks; code
  that depends on it names `inventory-feature` as its source, as
  [`docs/CONVENTIONS.md`](../CONVENTIONS.md) says; that repository is MIT-licensed (the
  maintainer, 2026-11-29).
- Follow-ups: protected credential columns, should the upstream schema offer them; the end of the
  MySQL mode once the Icinga Web 2 module uses the generic interface.

## Enforcement

Integration tests against MariaDB in the Dev Container cite this ADR with `Verifies:`. They
assert:

- in MySQL mode, the Rust hub writes the same rows as the PHP hub for the same change streams;
- the reads and writes of the Icinga Web 2 module work against a database the Rust hub serves;
- a second hub instance on the same database is refused;
- a rollback starts the PHP hub on the same database without loss.

A check of the build script asserts that the hub built without the feature depends on no MySQL
client. A test asserts that such a hub refuses the setting MySQL.
