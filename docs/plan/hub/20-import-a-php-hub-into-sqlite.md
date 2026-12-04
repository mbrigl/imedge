# Ticket: Import a PHP hub's database into SQLite, credentials encrypted, and distribute from it

## What to build

An operator imports the MySQL or MariaDB database of a PHP hub into the hub's SQLite database with
one command, and the edge nodes then receive their targets and credentials from SQLite (G-4, G-9).

The import needs a MySQL client, so only the build of `imedge-hub` with the MySQL mode carries the
command (DAT-hub-optionally-on-php-mysql §1, OPS-crates-chosen-per-port §4). A build without the
feature refuses it with a message that names the feature. The SQLite database the import writes is
the same for either build.

The import reads the PHP hub's database at version 14 or 15 through the MySQL adapter and writes
tenants, nodes with their stream positions, credentials, targets, every further entity, and the
inventory records. A position stored in the form of a Redis stream ID becomes the pair of the hub
link. The import reads every record and every stream position in one read transaction on a
consistent snapshot, at the isolation level REPEATABLE READ (`START TRANSACTION WITH CONSISTENT
SNAPSHOT`). A source whose PHP hub still runs thus yields no position ahead of its records. The PHP
hub stores a position after the batch's transaction, so a record may run ahead of its position. The
edge node then sends that change again, and the hub writes the same record again. The start of the
shadow operation of `docs/plan/hub/21-shadow-operation-of-the-hubs.md` relies on the snapshot,
since the PHP hub runs on. The switch stops the PHP hub before the import. The import encrypts each
credential with the key of
`docs/plan/hub/07-rest-writes-targets-and-credentials.md` before it writes it. It refuses a target
database that already holds inventory, and it never writes to the PHP hub's database, so that a
rollback finds it unchanged (DAT-central-store-own-schema, clauses 9 to 12).

The PHP hub leaves the tenant of several kinds of objects empty, and the import carries the
distinctions the hub's own schema makes:

- **lifecycles and environments:** the import marks the five default lifecycles and the three
  default environments, known by their fixed UUIDs in `schema/php-hub/central-schema.md`, as
  shared. It gives every other lifecycle or environment without a tenant to the default tenant,
  not shared, the way `docs/plan/hub/07-rest-writes-targets-and-credentials.md` records
  ([API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md));
- **RRD files:** the import records the tenant of each RRD file whose target exists: the tenant
  of that target. A file whose subject names no target at the import may be one of a deleted
  target. So the import records the default tenant for it only where the hub shows it never had a
  target, the way `docs/plan/hub/10-icinga-performance-data-into-rrd.md` records, and no tenant
  otherwise. No token reaches a file without a recorded tenant
  ([API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md));
- **other objects without a tenant**, such as vendors, models, addresses, and nodes, belong to the
  default tenant. An object of a tenant that references one of them keeps the reference, but a
  token of that tenant cannot write the reference again
  ([API-versioned-rest-management §17](../../adr/API-versioned-rest-management.md)). The import
  counts such references; the stop below hands them to the maintainer.

The PHP hub does not hold references across tenants apart: a target of tenant A may name a
credential, a lifecycle, or an environment of tenant B. The import refuses such a reference or
reports it per table, since the hub answers a delete through it with a conflict, by the
maintainer's decision 30 of 2026-12-02. A passphrase of the PHP hub's database longer than 64
octets is reported with its credential, not silently refused: the hub refuses it on every later
write of that credential.

The SQLite schema of `docs/plan/hub/23-rest-places-racks-and-devices.md` places a rack in one
facility at most and a device in one rack at most, where the keys of the PHP hub's placement tables
allow several. The import refuses a second placement of a rack or a device or reports it with its
table, and writes none of them silently. The PHP hub keeps a drawing's checksum as the 20 raw bytes
of its SHA-1; the SQLite schema keeps it as lower-case hex text, so the import hex-encodes it.

The SQLite schema of `docs/plan/hub/24-rest-classification-discovery-rules-and-reference-data.md`
keeps the reference data and the discovery in forms of its own, which the import converts:

- the prefix of a block of MAC addresses as lower-case hex text of its 24, 28, or 36 bits, where
  the PHP hub keeps raw octets;
- the first and the last address of a range of `data_ip_country_lite` in their text form, with the
  family `ipv4` or `ipv6`, where the PHP hub keeps raw octets and `IPv4` or `IPv6`;
- the settings of a discovery rule as the text of their JSON object, as the PHP hub keeps them;
- the address of a discovery candidate in the one canonical text form the REST interface writes:
  the PHP hub keeps its raw octets with IPv4 mapped into IPv6 (`::ffff:a.b.c.d`), which the import
  writes as the IPv4 address `a.b.c.d`, so that `::ffff:192.0.2.9` and `192.0.2.9` never stand
  apart under the unique key of rule, node, and address;
- every other address the import writes, the address of a target and both addresses of a range
  included, in that same canonical text form: IPv4 mapped into IPv6 as IPv4, and IPv6 in lower
  case with its longest run of zero groups compressed, since a list filter by an address finds
  only that form;
- a discovery candidate names a credential the hub knows, since migration 10 makes it a foreign
  key, so the import refuses or reports a candidate whose credential is missing, with its table;
- each row of the reference data gets an identifier of its own where the PHP hub keeps none; the
  name of a discovery rule is unique within its tenant regardless of case, so the import refuses
  or reports two names of one tenant that differ only in case, with their table.

The hub's command offers no import of reference data, so this import is the only way the hub gets
it, until a later ticket adds such a command (the proposed gap of the coverage table's rows of
the reference data).

## Acceptance criteria

- [ ] Given a MySQL database of a PHP hub, when it is imported, then the SQLite database holds the
      same inventory records, targets, and tenants, read through the repository port.
- [ ] Given that import, when the SQLite file is searched for every secret of the imported
      credentials, then none is found in plain text.
- [ ] Given a target database that holds inventory, when the import runs, then it refuses and writes
      nothing.
- [ ] Given an import, when it has finished, then the database of the PHP hub is unchanged.
- [ ] Given a PHP hub that ingests changes during the import, when the import has finished, then
      every change at or below each imported stream position is in the imported records, and the
      edge node's stream from that position leaves the same records as the PHP hub's.
- [ ] Given a build without the MySQL mode, when the import command runs, then it refuses with a
      message that names the feature.
- [ ] Given an imported database, when the imported nodes connect over the hub link, then each
      continues its change stream at the position the PHP hub stored for it.
- [ ] Given an imported database, when two edge nodes of two tenants connect, then each receives
      only its own targets and the credentials they use.
- [ ] Given an imported database and the same streams, when a PHP hub and the Rust hub in SQLite
      mode ingest them, then both databases hold the same inventory records.
- [ ] Given a PHP hub's database with the five default lifecycles, the three default
      environments, and a further lifecycle and environment without a tenant, when it is imported,
      then a token of every tenant reads the defaults as shared, and only a token of the default
      tenant reaches the further two.
- [ ] Given a PHP hub's database with an RRD file of a deleted target of a tenant and one of an
      Icinga host that never matched a target, when it is imported, then the first has no recorded
      tenant and no token reaches it, and the second belongs to the default tenant alone.
- [ ] Given a PHP hub's database with an object of a tenant that references an object without a
      tenant, other than a shared lifecycle or environment or the reference data, when it is
      imported, then the import reports the number of such references per table.
- [ ] Given a PHP hub's database with a target of tenant A that names a credential of tenant B,
      when it is imported, then the import refuses the reference or reports it with its table.
- [ ] Given a PHP hub's database with a passphrase longer than 64 octets, when it is imported,
      then the import reports the credential, naming no secret.

## Read first

- Touches: the SQLite adapter's crate, the MySQL adapter's crate (as the import's source),
  `crates/imedge-hub/`, `crates/imedge-app/`, `crates/imedge-contract-tests/hub-rows.py`,
  `docs/ARCHITECTURE.md`, `README.md`
- [API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md), and
  [API-versioned-rest-management §17](../../adr/API-versioned-rest-management.md).
- DAT-central-store-own-schema (clauses 9 to 12 and its *Enforcement*),
  DAT-hub-optionally-on-php-mysql §1, OPS-crates-chosen-per-port §4 and §10, the ADR on the key of
  `docs/plan/hub/07-rest-writes-targets-and-credentials.md`.
- Q-4 and G-4 of `docs/SPECIFICATION.md`, and its *Threats & Forbidden Actions*.
- `schema/php-hub/central-schema.md`, *Findings* 1 and 2.
- Glossary: **Credential**, **Tenant**, **Central schema**, **Stream position**.
- Prior art: the unreviewed branch `wip/rust-migration-14`, its import port and its encryption, for
  facts only.
- The seam: the import from MariaDB of the Dev Container into a database file; the hub and two edge
  nodes as processes for the distribution; `hub-rows.py` for the comparison with a PHP hub.

## Blocked by

- docs/plan/hub/18-configuration-from-mysql.md
- docs/plan/hub/19-icinga-web-2-through-the-hub.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, against MariaDB and a database file inside the Dev Container.
- The scope is one command of the hub and its reading through the MySQL adapter; a wrong result
  costs one revert of the ticket's commits on the `feat/` branch, and the PHP hub's database stays
  unchanged by construction.
- It touches data migration and credentials, which that ADR's clause 8 lets run unattended; the
  review checks it against the threats of the specification. It decides no ADR and changes no
  specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a difference between the imported and the source inventory, a secret
  found in the file, or a changed source database. The criteria prove it right.
- Stop when the MariaDB database of the Dev Container, or a fixture of a PHP hub's database the
  maintainer provides, holds an object of a tenant that references an object without a tenant,
  other than the reference data and the shared lifecycles and environments: a device model of a
  tenant that names a vendor without a tenant, or a target of a tenant on a node without a tenant,
  for example. The session hands the case with the count found per table to the maintainer. It
  makes no such object shared and moves none to a tenant itself.
- Stop when an entity of the source has no place in the SQLite schema, or when
  `scripts/check-all.sh` stays red three times for the same cause; then leave the state here and
  hand off.
