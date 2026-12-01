# Ticket: The hub built with the MySQL mode runs on the PHP hub's database, one hub at a time

## What to build

An operator with today's Icinga Web 2 builds `imedge-hub` with the Cargo feature of the MySQL mode
and sets the store to MySQL (DAT-hub-optionally-on-php-mysql §1, §2). The hub opens the PHP hub's
MariaDB or MySQL database with the `inventory-feature` schema, accepts it at version 14 or 15, with
or without the tenant column of racks, and runs no migration. It registers its edge nodes there as
the PHP hub does, so that Icinga Web 2 lists them. A hub built without the feature refuses the
setting MySQL with a message that names the feature. The default build holds no MySQL adapter and
no MySQL client.

A hub in MySQL mode starts no REST interface and listens on no REST port, by the maintainer's
decision of 2026-12-01
([API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md)). Icinga Web 2
keeps its direct access to the database and its own Grafana endpoints there. So no ticket of the
MySQL mode builds or tests REST against the MySQL adapter.

The MySQL adapter is the second implementation of the inventory repository port and the
configuration source, so it waits until the default path has given both ports their shape in
`docs/plan/hub/08-configuration-over-the-hub-link.md`. It starts here with what the hub needs to
open the database and register a node; the ingest follows in
`docs/plan/hub/17-change-streams-into-mysql.md` and the configuration in
`docs/plan/hub/18-configuration-from-mysql.md`.

The hub keeps the PHP hub's single instance lock (DAT-hub-optionally-on-php-mysql §6): it records
its process in the PHP hub's table of instances, refreshes the record every 3 seconds, sets its stop
time on a clean stop, and removes stopped records and those not refreshed for a minute when it
connects. It refuses to start while another fresh record exists, a PHP hub's included. The PHP hub
of the analysed commit checks nothing (`schema/php-hub/central-schema.md`, *Findings* 4), so a PHP
hub started second is not refused; the switch covers that case.

The MySQL adapter names the tables of the `inventory-feature` schema, which
ARC-php-hub-rows-in-adapter §6 forbids outside the PHP-hub adapter. Decision 5 of the
spec's *ADR impact* is proposed as
[ARC-php-schema-in-shared-crate](../../adr/ARC-php-schema-in-shared-crate.md), an ADR that
supersedes ARC-php-hub-rows-in-adapter and says where the names of the PHP hub may stand. The
maintainer accepted that decision in substance on 2026-11-30. The session reads the proposed ADR,
and no code is written before the maintainer has reviewed it
(NUC-decisions-are-proposed-then-accepted §4). This ticket's change lands the supersession, as the
spec's *ADR impact* says.

The build script builds and tests the hub with and without the feature, and a check fails where the
build without it depends on a MySQL client (DAT-hub-optionally-on-php-mysql, *Enforcement*).

## Acceptance criteria

- [ ] Given the tests of this ticket that cite DAT-hub-optionally-on-php-mysql with `Verifies:`,
      when the change lands, then its status line reads accepted, as the maintainer accepted it on
      2026-11-30, and `scripts/check-traceability.sh` passes.
- [ ] Given the tests of this ticket that cite the ADR of decision 5 with `Verifies:`, when the
      change lands, then that ADR's status line reads accepted, as the maintainer accepted the
      decision on 2026-11-30, and `scripts/check-traceability.sh` passes.
- [ ] Given that change, when the status line of ARC-php-hub-rows-in-adapter is read, then it reads
      superseded by the ADR of decision 5, and the ADR index lists its row under **Superseded and
      rejected**.
- [ ] Given that change, when the tree is searched for ARC-php-hub-rows-in-adapter, then no
      `Verifies:` marker and no citation outside `docs/adr/` and `docs/plan/` names it, and each
      names the ADR of decision 5 instead.
- [ ] Given MariaDB with the central schema at version 14, and another at version 15, when the hub
      built with the feature starts in MySQL mode on each, then it reports ready to systemd, runs no
      migration, and the schema compares equal to the one before.
- [ ] Given a database at a version other than 14 or 15, when the hub starts on it, then it refuses
      and names the version.
- [ ] Given the hub built with the feature, when it starts in MySQL mode, then it reports ready,
      it starts no REST interface, and no connection to the REST port of SQLite mode succeeds; the
      test cites [API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md).
- [ ] Given a hub built without the feature, when its configuration sets the store to MySQL, then it
      refuses to start with a message that names the feature.
- [ ] Given the build script, when it runs, then it builds `imedge-hub` statically with and without
      the feature for x86_64 and aarch64 musl, and `cargo tree` of the build without the feature
      lists no MySQL client.
- [ ] Given MariaDB at version 15 and no node, when an edge node connects over the hub link, then
      the database holds one node row with its UUID and name at the position `0-0`; and when the
      edge node reconnects, the row stays as it was.
- [ ] Given a running Rust hub in MySQL mode, when a second Rust hub starts on the same database,
      then the second one refuses to start and names the first one's host and process.
- [ ] Given a fresh record of a PHP hub, when the Rust hub starts on that database, then it refuses
      to start.
- [ ] Given a stopped record and one not refreshed for a minute, when the hub starts, then it
      removes both and starts.
- [ ] Given the change, when the architecture test searches for the names that
      ARC-php-hub-rows-in-adapter §6 guarded, then it holds as the ADR of decision 5 says.

## Read first

- Touches: the MySQL adapter's crate (new, placed as the ADR of decision 5 says),
  `crates/imedge-hub/`, `crates/imedge-app/`, `crates/imedge-node/tests/architecture.rs`,
  `Cargo.toml`, `deny.toml`, `scripts/check-build.sh`, `scripts/test-check-build.sh`,
  `docs/ARCHITECTURE.md`, `docs/CONVENTIONS.md`, `docs/adr/README.md`,
  `docs/adr/ARC-php-hub-rows-in-adapter.md`, `docs/adr/ARC-php-schema-in-shared-crate.md` (its
  status line),
  `docs/backlog/php-peer-types-held-for-tests-alone.md`, `schema/php-hub/`, and the crates that cite
  the superseded ADR: `crates/imedge-adapter-php-hub/`, `crates/imedge-node/`,
  `crates/imedge-domain/`, `crates/imedge-wire/`, `crates/imedge-adapter-pki/`,
  `crates/imedge-adapter-compat/`
- DAT-hub-optionally-on-php-mysql (whole), ARC-php-hub-rows-in-adapter, ARC-roles-by-composition §5,
  OPS-crates-chosen-per-port §4 (`sqlx` with MySQL and rustls on `ring`),
  SEC-no-system-libraries, ARC-php-schema-in-shared-crate, the proposed ADR of decision 5, and
  [API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md).
- `schema/php-hub/central-schema.md`, *Migrations*, the node table, the table of instances, and
  *Findings* 1, 2, and 4.
- Glossary: **Hub node**, **Central schema**.
- The golden path: the SQLite adapter of `docs/plan/hub/02-hub-store-in-sqlite.md`, the first
  implementation of the same port, and the registration of
  `docs/plan/hub/03-hub-link-registers-an-edge-node.md`.
- The seam: the program as a process against MariaDB of the Dev Container, as
  `crates/imedge-contract-tests/php-mesh.py` starts it; the MySQL adapter's tests; the build
  script's self-test.

## Blocked by

- docs/plan/hub/08-configuration-over-the-hub-link.md
- docs/plan/hub/15-enrollment-with-a-one-time-token.md

## Mode

with the human until the maintainer has reviewed ARC-php-schema-in-shared-crate, the ADR of
decision 5 of the spec's *ADR impact*: no code is written before that review. Once it is
reviewed, the ticket runs unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, inside the Dev Container, against its MariaDB.
- The scope is opening the PHP hub's database, the registration of a node, the single instance
  lock, the REST interface left off, the build with and without the feature, and the moved
  citations; a wrong result costs one
  revert of the ticket's commits on the `feat/` branch.
- It touches the compatibility contract and peer links, which that ADR's clause 8 lets run
  unattended; the review checks it against the threats of the specification. Its ADR is the
  maintainer's to accept (clause 12); it is proposed already, and the session changes no
  specification.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate, `Cargo.toml`, and `docs/ARCHITECTURE.md` with the tickets around it.
- A wrong result shows as a migration run, a changed schema, or a second hub started on the same
  database. The criteria prove it right.
- Stop when the database needs a column the schema description lacks, or when
  `scripts/check-all.sh` stays red three times for the same cause; then leave the state here and
  hand off.

The status flip of DAT-hub-optionally-on-php-mysql carries the maintainer's recorded acceptance of
2026-11-30, and the human's merge of the `feat/` branch lands it.
