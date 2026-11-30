# Ticket: REST version 1 with tenant tokens reads nodes and inventory, and lists what it must cover

## What to build

The first slice of G-7. An integrator holds a token bound to one tenant and reads the hub's nodes
and the inventory of the tenant's targets under `/api/v1`, with an OpenAPI document generated from
the code. The interface names no SQL table, no Redis position, and no Icinga term
(API-versioned-rest-management, clauses 1 to 5).

The REST adapter calls only the management port of the hub. Its tokens follow
SEC-rest-tokens-per-tenant: each bound to one tenant and one role, `read` or `admin`, shown once
when the hub issues it, stored only as a hash, revocable at once, and never logged. The tenant of a
request comes from its token alone. A command of the hub issues and revokes tokens. It goes through
the running hub's admin socket, `/run/imedge-hub/admin.sock`, so that a revocation takes effect at
once. Only the hub process opens the database file while it runs (DAT-central-store-own-schema §3),
and the token file likewise. The hub keeps the hashes in its token file, a file of its own in its
state directory `/var/lib/imedge-hub` with mode 0600. The backup command of
`docs/plan/hub/02-hub-store-in-sqlite.md` copies the token file beside the database copy, with the
same mode. The token file lies apart from the SQLite database file and never in the MySQL database.
So the schema stays unchanged in MySQL mode, and the switch's replacement of the SQLite file keeps
the tokens. The session records the token file in the architecture overview.

A node, a target, or an inventory record without a tenant belongs to the shared default tenant, by
the maintainer's decision of 2026-11-30, and a token of the default tenant reads them.

The coverage table of API-versioned-rest-management §6 starts here. The session lists every access
of `icingaweb2-module-imedge` at the commit `docs/reference/README.md` names:

- each read and write of the central database by its forms, views, and CLI commands, in every
  table of the 39 of `schema/php-hub/central-schema.md` that it reads or writes;
- each method of its JSON API in `application/controllers/RestApiMethods.php`;
- each Grafana endpoint of `application/controllers/GrafanaController.php`
  (API-versioned-rest-management §8);
- each call of the compat RPC, `snmp.*` and `inventory.shipConfig*` among them.

The session assigns each access to one of these:

- the operation of this ticket that replaces it;
- the open ticket of this plan that builds its operation (API-versioned-rest-management §9):
  - `docs/plan/hub/07-rest-writes-targets-and-credentials.md` for the writes of targets,
    credentials, and assignments;
  - `docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md` for the reads of measurements
    and graphs of edge nodes, the discovery calls, and the Grafana endpoints;
  - `docs/plan/hub/10-icinga-performance-data-into-rrd.md` for the reads of the hub's own metric
    store;
  - `docs/plan/hub/23-rest-places-racks-and-devices.md` for the reads and writes of places, racks,
    and devices;
  - `docs/plan/hub/24-rest-classification-discovery-rules-and-reference-data.md` for the reads and
    writes of every other table;
  - `docs/plan/hub/25-rest-json-api-and-compat-calls-of-the-module.md` for the methods of the JSON
    API and the calls of the compat RPC no other ticket covers;
- a gap it proposes, with its reason (API-versioned-rest-management §7).

A token reads one tenant only. So the session lists each access of the module that reads or writes
across tenants as a proposed gap, with its reason, even where an operation covers its single-tenant
part. Whether the interface needs a scope across tenants is the maintainer's question, not this
ticket's.

The module's source at the analysed commit is not in this tree, so the test compares the table
with two lists in the tree:

- an extract of the module's accesses, which the session records from the module at the commit
  `docs/reference/README.md` names: each table it reads or writes, each method of
  `RestApiMethods.php`, each Grafana endpoint, and each call of the compat RPC, with the file and
  line of each; the extract names its source as `docs/CONVENTIONS.md` asks, *What rests on
  upstream code names its source*;
- the tables of `schema/php-hub/central-schema.md`, so that a table the extract misses still needs
  a row or a stated reason.

The table and the extract are test data, committed side by side in `crates/imedge-contract-tests/`,
which holds the compatibility contract of Icinga Web 2 already. They do not live in the REST
adapter's crate: API-icinga-via-compat-adapter §2 makes the compat RPC adapter the only code that
knows Icinga Web 2, and API-versioned-rest-management §2 keeps Icinga terms out of the interface.
The test reads the table. It fails for an access of the extract without a row, and for a row
without an operation, an accepted gap, or an open ticket. It fails for a row that names a ticket
whose file is gone and no operation. Each later ticket thus fills its rows before it lands.

## Acceptance criteria

- [ ] Given the tests of this ticket that cite SEC-rest-tokens-per-tenant and
      API-versioned-rest-management with `Verifies:`, when the change lands, then both status lines
      read accepted, as the maintainer accepted them on 2026-11-30, and
      `scripts/check-traceability.sh` passes.
- [ ] Given the generated OpenAPI document, when it is searched for the table names of the schema
      description, Redis positions, or Icinga terms, then none is found.
- [ ] Given two tenants, when a token of one requests a node, a target, or an inventory record of
      the other, then the request is refused, and the answer does not tell whether the item exists.
- [ ] Given rows without a tenant, when a token of the default tenant lists nodes, targets, and
      inventory, then it receives them, and a token of another tenant does not.
- [ ] Given a request without a token, with an unknown token, or with a revoked token, when it
      arrives, then it is refused.
- [ ] Given a token issued by the command, when the token file is searched for it, then it is not
      found in plain text, and no log holds it.
- [ ] Given an issued token, when the SQLite database file is replaced by another, then the token
      still authorises its requests, and the token file has mode 0600.
- [ ] Given a running hub, when the command issues or revokes a token, then it reaches the hub
      over its admin socket and opens no file of the hub itself, and a revoked token is refused at
      its next request.
- [ ] Given an issued token, when the backup command runs, then the backup holds the token file
      with mode 0600, and a hub restored from the backup authorises the token.
- [ ] Given a token of the role `read`, when it calls an operation of the role `admin`, then the
      request is refused.
- [ ] Given a token of a tenant, when it lists the nodes and the inventory of a target, then it
      receives the records the hub's database holds for that tenant.
- [ ] Given the coverage table, when its test runs, then each access of the module at the analysed
      commit has a row, and each row names an operation, an accepted gap, or an open ticket of this
      plan.
- [ ] Given the coverage table, when its test compares it with the recorded extract of the module
      at the analysed commit, then it holds rows for each table the module reads or writes, each
      method of `RestApiMethods.php`, each Grafana endpoint, and each call of the compat RPC.
- [ ] Given the tables of `schema/php-hub/central-schema.md`, when the test compares them with the
      coverage table, then each table has a row or a stated reason why the module never reaches it.
- [ ] Given the REST adapter's crate, when its source is searched for the coverage table, the
      extract, or an Icinga term, then none is found.
- [ ] Given a row that names a ticket whose file is gone and no operation, when the test runs, then
      it fails.

## Read first

- Touches: `crates/imedge-adapter-rest/` (new), `crates/imedge-contract-tests/` (the coverage table,
  the extract, and their test), `crates/imedge-hub/`, `crates/imedge-app/`, the
  SQLite adapter's crate, `Cargo.toml`, `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- API-versioned-rest-management (whole), SEC-rest-tokens-per-tenant, OPS-crates-chosen-per-port §7.
- `docs/SPECIFICATION.md`, G-7 and *Threats & Forbidden Actions*: a REST client of another tenant.
- `docs/reference/README.md`, the commit of `icingaweb2-module-imedge`;
  `docs/reference/de/analyse.md` on the module's accesses; `schema/php-hub/central-schema.md`,
  *Areas*.
- Glossary: **Management port**, **Tenant**, **Inventory record**.
- The golden path: the management port of the node in `crates/imedge-app/src/management.rs`, which
  the compat RPC already calls.
- The seam: the REST adapter against the management port with a fake repository; the hub as a
  process for the token command; the test of the coverage table.

## Blocked by

- docs/plan/hub/04-change-streams-over-the-hub-link.md
- docs/plan/hub/05-hub-ingest-benchmark.md

## Mode

with the human: the module reads across tenants, so the stop on such accesses fires for certain.
The maintainer accepts each proposed gap or names a ticket for it before the ticket lands. Up to
that hand-off, the session works unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, the search of the OpenAPI document and the coverage table among
  them.
- The scope is a new adapter and its wiring in the hub; a wrong result costs one revert of the
  ticket's commits on the `feat/` branch.
- It touches tenant isolation and tokens, which that ADR's clause 8 lets run unattended; the review
  checks it against the threats of the specification. It decides no ADR (clause 12). A gap in the
  coverage table is the maintainer's to accept, so the session accepts none itself. The status
  flips carry the maintainer's recorded acceptance of 2026-11-30, and the human's merge of the
  `feat/` branch lands them.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a refused request that passes, a token found in the token file, or an
  access of the module missing from the table. The criteria prove it right.
- Stop when an access fits no operation and no named ticket, or acts across tenants. The session
  then completes the table, marks each such access as a proposed gap with its reason, and hands the
  list of proposed gaps to the maintainer. The maintainer accepts each gap or names a ticket for it.
- Stop also when an endpoint would need a term the interface must not name, when the module's
  accesses cannot be read from the analysed commit, or when `scripts/check-all.sh` stays red three
  times for the same cause; then leave the state here and hand off.
