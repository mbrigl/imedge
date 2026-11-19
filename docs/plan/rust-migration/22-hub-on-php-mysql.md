# Ticket: Run the hub on the PHP hub's MySQL database for Icinga Web 2

## What to build

Step 2 of the migration: the hub, after every edge node runs Rust.

An operator who runs Icinga Web 2 sets the Rust hub to MySQL mode, and the hub works on the MySQL
or MariaDB database of the PHP hub with the `inventory-feature` schema unchanged. It implements the
repository port of the SQLite ticket a second time: it writes the change streams of its nodes into
the tables and columns of that schema as the PHP hub does, keeps the single instance lock in the
database, and registers nodes as the PHP hub does. It needs no import and never changes the
schema. Icinga Web 2 keeps reading and writing the same database. Code that depends on the schema
carries the marker of `docs/CONVENTIONS.md` with the kind `interface` while the licence of
`inventory-feature` is unsettled. Everything is tested in the Dev Container against MariaDB, as
the baseline ticket sets it up.

## Acceptance criteria

- [ ] Given the same change streams, when a PHP hub and a Rust hub in MySQL mode each write them
      into a database of the same schema, then both databases hold the same rows.
- [ ] Given a database the Rust hub serves in MySQL mode, when the Icinga Web 2 module reads it and
      stores and deletes targets through its forms and its discovery command, then it works and the
      hub picks up the changes.
- [ ] Given a running hub in MySQL mode, when a second hub, PHP or Rust, starts on the same
      database, then the second one is refused.
- [ ] Given the schema at the analysed commit, when the hub starts in MySQL mode, then it runs no
      migration of its own and leaves the schema unchanged.
- [ ] Given the benchmark, when it measures changes per second in the database in MySQL mode, then
      the Rust hub reaches at least the baseline.

## Read first

- Touches: `crates/imedge-adapter-sql/`, `crates/imedge-app/`, `crates/imedge-node/`
- [DAT-hub-optionally-on-php-mysql](../../adr/DAT-hub-optionally-on-php-mysql.md),
  [OPS-crates-chosen-per-port](../../adr/OPS-crates-chosen-per-port.md),
  [SEC-no-system-libraries](../../adr/SEC-no-system-libraries.md).
- The schema description of the protocol and schema ticket.
- Glossary: **Hub node**, **Change stream**, **Tenant**.

## Blocked by

- docs/plan/rust-migration/14-inventory-repository.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks that the schema stays unchanged and that Icinga Web 2 keeps working.
