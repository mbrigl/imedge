# DAT-mysql-mode-ends-with-rest: The hub optionally runs on the PHP hub's MySQL database, without traps, Icinga ingest, or backup, until Icinga Web 2 uses REST

- **Status:** 🟡 proposed
- **Date:** 2026-12-07
- **Deciders:** Project maintainer
- **Applies to:** the MySQL adapter of the inventory repository and the configuration source, the store setting of the hub, the switch of the hub in MySQL mode, what a hub in MySQL mode serves, ingests, forwards, and backs up, and the end of the MySQL mode
- **Supersedes:** [DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md)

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
feature. [DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md) records these
decisions. Its clauses 1 to 8 stand here unchanged, under the same numbers, so that a citation of
a clause keeps its meaning.

That ADR left two questions open:

- **The end.** It named "the end of the MySQL mode once the Icinga Web 2 module uses the generic
  interface" as a follow-up. No document said when or how the mode ends.
- **What the mode carries.** The hub plan built the MySQL mode with the admin socket, the hub
  link, the change streams, the distribution, and the local socket alone.
  - [API-versioned-rest-management §26](API-versioned-rest-management.md) keeps REST off in MySQL
    mode, by the maintainer's decision of 2026-12-01.
  - The hub's configuration refuses the receivers of Icinga's performance data and the export
    beside MySQL. It keeps the hub's own metric store, which the local socket answers for.
  - The hub in MySQL mode reads no trap stream of an edge node, so it forwards no trap.
  - Its backup command writes nothing and names the database server's tools.

  No ADR and no ticket said whether the mode gets these
  (the backlog entry `mysql-mode-without-icinga-ingest-traps-and-backup`, deleted by the design
  revision of 2026-12-07).

The MySQL mode was the largest driver of complexity in the hub plan:

- every finding of the shadow operation had a variant per mode;
- the inventory repository grew a second read for the mode, `every_nodes_records`;
- the mode has a race of REPEATABLE READ that SQLite mode does not have;
- the build script builds and tests the hub twice.

On 2026-12-07 (decision 48) the maintainer decided:

- the MySQL mode ends when the Icinga Web 2 module uses REST: one import into SQLite, and a later
  release drops the feature; the plan of the module's move names the release;
- a hub in MySQL mode carries no trap forwarding, no Icinga ingest, and no backup; G-10 holds in
  SQLite mode only.

The specification states both under *Constraints*. G-4 compares the central inventory of a Rust
hub with the one of a PHP hub, in either mode.

## Decision

We will let the hub run optionally on the PHP hub's MySQL database, without traps, Icinga
ingest, or backup, until Icinga Web 2 uses REST.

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
9. **What the MySQL mode carries.**
   - The hub in MySQL mode must start no REST interface, as
     [API-versioned-rest-management §26](API-versioned-rest-management.md) says.
   - The hub in MySQL mode must ingest no performance data of Icinga 2 and must export none.
   - Its configuration must refuse each receiver of the Icinga ingest and the export beside the
     setting MySQL. It may keep the hub's own metric store, which the local socket answers for.
   - The hub in MySQL mode must read no trap stream of an edge node and must forward no trap.
   - The backup command of a hub in MySQL mode must write no backup. Its message must name the
     database and say that the tools of the database server back it up.
10. **The end of the MySQL mode.**
    - The MySQL mode must end once the Icinga Web 2 module uses the REST interface.
    - The operator must then import the database of each hub in MySQL mode into SQLite once, by
      the import of [DAT-central-store-own-schema §9](DAT-central-store-own-schema.md). The hub
      then runs in SQLite mode.
    - A release after the one that moves the module must drop the MySQL mode.
    - The plan of the module's move must name that release.
    - Dropping the mode must keep the import from a PHP hub and `imedge-hub compare`, so that an
      installation of the PHP hub can still move to the Rust hub (the maintainer's decision of
      2026-12-07).

**Out of scope:**

- the hub's own store, which [DAT-central-store-own-schema](DAT-central-store-own-schema.md)
  decides;
- encryption of the credential columns, which Icinga Web 2 writes in plain text today;
- the move of the Icinga Web 2 module to the REST interface;
- the release that drops the MySQL mode, which the plan of that move names;
- what of the MySQL adapter that release keeps for the import of a PHP hub's database, which
  [DAT-central-store-own-schema §9](DAT-central-store-own-schema.md) still needs;
- the local socket of the hub, which
  [API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md) gives to the MySQL
  mode alone, so that it ends with the mode.

## Latitude

None.

## Alternatives considered

- **The hub's own store only** — today's Icinga Web 2 module stops working until it moves to the
  generic interface, which a later plan builds.
- **MySQL only** — every installation then needs a database server, also one without Icinga
  Web 2.
- **The MySQL mode in every build, chosen by a setting** — the first draft of
  DAT-hub-optionally-on-php-mysql. The maintainer chose a Cargo feature, so that the default hub
  carries no MySQL code.
- **A copy of the hub's own inventory into MySQL for Icinga Web 2** — two stores to keep in step,
  and the module's writes would need a way back.
- **The MySQL mode as a permanent mode** — the build, the tests, and every later feature of the
  hub keep a variant per mode. The mode exists for today's module alone.
- **The MySQL mode gains the forwarding of traps and the Icinga ingest** — G-10 then holds in
  both modes. But the client reads the traps over REST, which MySQL mode does not serve. The PHP
  hub's schema records no tenant of an RRD file, so the files of the ingest would reach Icinga Web
  2 without the tenant that SQLite mode records. Each would be built and tested twice for a mode
  that ends.
- **A backup command of the hub in MySQL mode** — it would copy what the database server's own
  tools copy already, and it would need the server's credentials and locks.
- **The end at a fixed date** — a date can pass before the module moves, and the installations
  with Icinga Web 2 would lose their hub. The condition follows the module.
- **The end in the release that moves the module** — an operator then has no release that runs
  both the moved module and the import from the MySQL mode, and so no step between the two.
- **The end without an import** — the hub's inventory of the MySQL mode would be lost, or the
  operator would start again from the PHP hub's database, which the Rust hub has written since.

## Sources / Prior art

- `inventory-feature` at the analysed commit: `schema/` and its migrations
- `icingaweb2-module-imedge`: `library/Imedge/Db/DbFactory.php`, the forms that store objects, and
  `application/clicommands/DiscoveryCommand.php`
- [Target architecture, section 11](../reference/de/zielarchitektur.md)
- The MySQL mode as built: `StoreSection::check` and `IcingaSection::receiver` of
  `crates/imedge-hub/src/config.rs`, `crates/imedge-hub/src/mysql.rs`, and `back_up` of
  `crates/imedge-adapter-php-mysql/src/lib.rs`
- The revision ticket of 2026-12-07 that planned the end of the MySQL mode, and the maintainer's
  decision 48 on it

## Consequences

- Positive: Icinga Web 2 keeps working unchanged, before and after the hub switches.
- Positive: the hub switch and its rollback are a stop and a start on the same database.
- Positive: the default build carries no MySQL client and no code of the PHP schema.
- Positive: the MySQL mode has an end, so its second adapter, its second read, and its second
  build go with a named release.
- Positive: traps, the Icinga ingest, the export, and the backup exist in SQLite mode alone, and
  each is built and tested once.
- Negative / trade-offs: the repository is built twice, once for the hub's own store and once for
  MySQL, until the release that drops the mode.
- Negative / trade-offs: the build script must build and test the hub with and without the
  feature until then.
- Negative / trade-offs: in MySQL mode the credentials stay in plain text in the central
  database, as Icinga Web 2 writes them.
- Negative / trade-offs: in MySQL mode the hub follows the upstream schema and its quirks; code
  that depends on it names `inventory-feature` as its source, as
  [`docs/CONVENTIONS.md`](../CONVENTIONS.md) says; that repository is MIT-licensed (the
  maintainer, 2026-11-29).
- Negative / trade-offs: an installation in MySQL mode gets no traps through the hub. An edge
  node keeps its traps within the bounds of its trap stream and drops them unread.
- Negative / trade-offs: an installation in MySQL mode stores no performance data of Icinga in
  the hub's metric store and exports none to ClickHouse.
- Negative / trade-offs: the operator backs up the database with the tools of its server, and the
  hub's state directory, with its CA and its token file, with the tools of the host. No command
  of the hub does either in MySQL mode.
- Negative / trade-offs: the comparison of the shadow operation leaves out the RRD files of each
  hub's own metric store in MySQL mode, which G-4 names as a known difference.
- Follow-ups:
  - protected credential columns, should the upstream schema offer them;
  - the plan of the module's move, which names the release that drops the MySQL mode and the
    runbook of the one import;
  - the citations of DAT-hub-optionally-on-php-mysql in the tests, which move to this ADR with
    its acceptance.

## Enforcement

Integration tests against MariaDB in the Dev Container cite this ADR with `Verifies:`. They
assert:

- in MySQL mode, the Rust hub writes the same rows as the PHP hub for the same change streams;
- the reads and writes of the Icinga Web 2 module work against a database the Rust hub serves;
- a second hub instance on the same database is refused;
- a rollback starts the PHP hub on the same database without loss;
- a hub in MySQL mode starts no REST interface and listens on no REST port;
- a hub in MySQL mode asks no edge node for its trap stream;
- the backup command of a hub in MySQL mode writes nothing, and its message names the database.

A check of the build script asserts that the hub built without the feature depends on no MySQL
client. A test asserts that such a hub refuses the setting MySQL. A test of the hub's
configuration asserts that the setting MySQL refuses `[rest]`, each receiver of the Icinga
ingest, and the export. The same test asserts that the setting keeps the hub's own metric
store.

No test decides clause 10. The plan of the module's move names the release that drops the MySQL
mode, and the review of that plan checks it.
