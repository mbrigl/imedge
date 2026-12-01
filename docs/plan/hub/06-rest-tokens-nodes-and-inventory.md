# Ticket: REST version 1 with tenant tokens: the generic core reads nodes and inventory, and maps what it must cover

## What to build

The first slice of G-7. An integrator holds a token bound to one tenant and reads the hub's nodes
and the inventory of the tenant's targets under `/api/v1`, with an OpenAPI document generated from
the code. The interface names no SQL table, no Redis position, and no Icinga term
([API-versioned-rest-management §1](../../adr/API-versioned-rest-management.md) to
[API-versioned-rest-management §7](../../adr/API-versioned-rest-management.md)).

**The generic core.** By the maintainer's decision of 2026-12-01, the REST adapter is built as
generic resources plus a few special operations. This ticket builds the core that every later
REST ticket registers its types in:

- a resource description per object type, as
  [API-versioned-rest-management §13](../../adr/API-versioned-rest-management.md) lists it: the
  fields and their types, the required fields, the reference fields and the type each names, the
  tenant binding, the token role that reads and the one that writes, the generic operations the
  type offers, its filters, and its validation rules;
- the tenant binding as one of the three of
  [API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md): own tenant,
  through a parent, or shared and read-only for tenants, the last only for the types
  [API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md) names;
- a registry of the descriptions, from which the core derives list with filter and paging, get,
  create, update, and delete, the tenant check, the role check, the validation of each write, and
  the type's part of the OpenAPI document
  ([API-versioned-rest-management §19](../../adr/API-versioned-rest-management.md));
- the rules the core derives for every type
  ([API-versioned-rest-management §17](../../adr/API-versioned-rest-management.md)): a reference
  names an object of the token's tenant or a shared object; a create checks each reference it
  sets; an update writes only the fields the request names and checks only the reference fields
  it writes; a created object takes the token's tenant; an update changes neither tenant nor
  parent; an object of another tenant, and a refused reference to one, answer exactly as a missing
  object; the counts and totals of a list cover only the token's objects;
- a router whose routes are exactly those the core derives from the registry, plus the routes of
  the special operations
  ([API-versioned-rest-management §20](../../adr/API-versioned-rest-management.md));
- the names of a description are the interface's own, never a table or a column of the PHP hub
  ([API-versioned-rest-management §18](../../adr/API-versioned-rest-management.md)).

The first types it registers are the nodes, the targets, and the record types of the inventory
that scenarios write. They are read-only here: the hub link registers nodes, the change streams
write the inventory, and `docs/plan/hub/07-rest-writes-targets-and-credentials.md` makes targets
writable. Each description offers list and get. A node and a target are bound to their own tenant.
A record of the inventory carries no tenant and is bound through its target as parent. The tests
of the core build a registry of their own, apart from the hub's, with a writable type with a
reference field, a type bound through a parent, and a shared type. So create, update, delete,
validation, the rules of references, and the shared binding are proven before ticket 07 registers
the first writable type of the inventory. The check that only the types of
[API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md) declare the shared
binding runs over the hub's registry; the test registry of the core is exempt, as the ADR's
*Enforcement* says. The tests of tenant and role
isolation iterate over the registry, so each type a later ticket registers is covered without a new
test of isolation.

**Tenants and tokens** are managed by the hub's command alone, by the maintainer's decision of
2026-12-01 ([API-versioned-rest-management §5](../../adr/API-versioned-rest-management.md)). The
REST interface offers no operation on tenants or tokens. The command creates, renames, lists, and
deletes a tenant that holds no object. It issues and revokes tokens. Tokens follow
SEC-rest-tokens-per-tenant: each bound to exactly one tenant and one role, `read` or `admin`, shown
once when the hub issues it, stored only as a hash, revocable at once, and never logged. The tenant
of a request comes from its token alone
([API-versioned-rest-management §3](../../adr/API-versioned-rest-management.md)). The command goes
through the running hub's admin socket, `/run/imedge-hub/admin.sock`, so that a revocation takes
effect at once. Only the hub process opens the database file while it runs
(DAT-central-store-own-schema §3), and the token file likewise. The hub keeps the hashes in its
token file, a file of its own in its state directory `/var/lib/imedge-hub` with mode 0600. This
ticket extends the backup command of `docs/plan/hub/02-hub-store-in-sqlite.md`, which carries one
file, the database copy, over the admin socket (`ok <length>`): the command copies the token file
beside the database copy, with the same mode, and the admin protocol carries more than one file.
The token file lies apart from the SQLite database file, so the switch's replacement of the SQLite
file keeps the tokens. The hub serves REST only in SQLite mode
([API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md)); the hub in MySQL
mode of `docs/plan/hub/16-mysql-mode-opens-the-php-hub-database.md` starts none. The session
records the token file, the hub's command, and the generic core in the architecture overview.

A node, a target, or an inventory record without a tenant belongs to the shared default tenant,
by the maintainer's decision of 2026-11-30, and a token of the default tenant reads them. Ticket
04 stores a record for a target the hub does not know with a NULL tenant; this ticket must store
that missing tenant apart from the default tenant, since by the maintainer's decision of
2026-12-01 no token reaches it.

**The coverage table**
([API-versioned-rest-management §8](../../adr/API-versioned-rest-management.md)) starts here, one
row per table of the central schema, not per access. The session records from
`icingaweb2-module-imedge` at the commit `docs/reference/README.md` names:

- each table of the 39 of `schema/php-hub/central-schema.md` that its forms, views, and CLI
  commands read or write, and whether each access reads or writes;
- each method of its JSON API in `application/controllers/RestApiMethods.php`;
- each Grafana endpoint of `application/controllers/GrafanaController.php`
  ([API-versioned-rest-management §11](../../adr/API-versioned-rest-management.md));
- each call of the compat RPC, `snmp.*` and `inventory.shipConfig*` among them.

The table then holds:

- one row per table of the central schema: whether the module reads it, writes it, both, or never
  reaches it; the resource type with its operations, or the special operation, that serves each
  read and each write; whether the table maps to the type itself or to a field of it; the type's
  tenant binding; for the binding through a parent, the column that names the parent; and, for a
  field, the column that links the table to the owning type's table, such as the facility's
  column of its map drawing for the raw SVG drawings
  ([API-versioned-rest-management §16](../../adr/API-versioned-rest-management.md)). A type bound
  to a tenant means one bound to its own tenant or through a parent, so a table may map to a field
  of a type bound through a parent, as the archives of RRD files do;
- one row per special operation that serves an access: measurements and the Grafana endpoints, and
  calls to edge nodes;
- one row per method of the JSON API, per Grafana endpoint, and per call of the compat RPC, each
  naming the resource type with the operation or filter that answers it, or the special operation
  that replaces it.

Each of the 39 tables is served by a resource type or a special operation, is never reached by the
module with the reason, or is a named gap with its reason
([API-versioned-rest-management §9](../../adr/API-versioned-rest-management.md)). A table the
module never reaches, such as one the hub alone writes, needs no acceptance. Until its type or
operation exists, a row names the open ticket of this plan that builds it
([API-versioned-rest-management §12](../../adr/API-versioned-rest-management.md)):

- `docs/plan/hub/07-rest-writes-targets-and-credentials.md` for the writes of targets, and for the
  resource types of credentials, their assignments, lifecycles, and environments;
- `docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md` for the special operations of
  measurements and graphs of edge nodes and of the calls to edge nodes, the discovery calls among
  them, and for the Grafana endpoints;
- `docs/plan/hub/10-icinga-performance-data-into-rrd.md` for the reads of the hub's own metric
  store;
- `docs/plan/hub/23-rest-places-racks-and-devices.md` for the area *Places, racks, devices*;
- `docs/plan/hub/24-rest-classification-discovery-rules-and-reference-data.md` for the tables of
  every other area;
- `docs/plan/hub/25-rest-json-api-and-compat-calls-of-the-module.md` for the rows of the methods
  of the JSON API and the calls of the compat RPC.

No access crosses tenants over REST, by the maintainer's decision of 2026-12-01. So the session
lists each access of the module that reads or writes across tenants as a named gap with its
reason, even where a resource type covers its single-tenant part
([API-versioned-rest-management §10](../../adr/API-versioned-rest-management.md)). An access is
across tenants when one access reads or writes the objects or the records of more than one
tenant. The extract records, for each access, whether the module limits it to one tenant, with
the condition at its file and line, and the test decides the class from that record. Its row names
the class of gaps across tenants, which the maintainer accepted as a whole on 2026-12-01, so the
gap needs no acceptance by itself. Where such an access manages tenants or tokens, its row names
the hub's command that serves it.

The module's source at the analysed commit is not in this tree, so the test compares the table
with two lists in the tree:

- an extract of the module's accesses, which the session records from the module at the commit
  `docs/reference/README.md` names: each table it reads or writes, with the kind of each access,
  each method of `RestApiMethods.php`, each Grafana endpoint, and each call of the compat RPC, with
  the file and line of each, and whether the module limits each access to one tenant; the extract
  names its source as `docs/CONVENTIONS.md` asks, *What rests on upstream code names its source*;
- the 39 tables of `schema/php-hub/central-schema.md`, with the tenant column and the other columns
  of each.

The table and the extract are test data, committed side by side in `crates/imedge-contract-tests/`,
which holds the compatibility contract of Icinga Web 2 already. They do not live in the REST
adapter's crate: API-icinga-via-compat-adapter §2 makes the compat RPC adapter the only code that
knows Icinga Web 2, and
[API-versioned-rest-management §2](../../adr/API-versioned-rest-management.md) keeps Icinga terms
out of the interface. The test reads the table, the extract, and the central schema, and fails as
the *Enforcement* of API-versioned-rest-management lists:

- for a table without a row, or whose row names no resource type, special operation, reason why
  the module never reaches it, named gap, or open ticket;
- for a table the module writes whose row names neither a type that offers a write nor a special
  operation that writes;
- for a table whose tenant column or parent column does not fit the binding its row names
  ([API-versioned-rest-management §16](../../adr/API-versioned-rest-management.md));
- for a table that maps to a field of a type not bound to a tenant, or whose row names a linking
  column the central schema lacks or one that leads neither to the owning type's table nor to a
  table that maps to a field of the same type;
- for a row in the class of gaps across tenants whose access the extract records as limited to
  one tenant, or whose access reaches neither the table of tenants, nor a table with a tenant
  column, nor a table bound through a parent, nor a table that maps to a field of a type bound to
  a tenant;
- for a method, a Grafana endpoint, or a compat call of the extract without a row;
- for a row that names a ticket whose file is gone and no resource type, special operation, table
  the module never reaches, or accepted gap.

Each later ticket thus fills its rows before it lands.

## Acceptance criteria

- [ ] Given the tests of this ticket that cite SEC-rest-tokens-per-tenant and
      API-versioned-rest-management with `Verifies:`, when the change lands, then both status lines
      read accepted, carrying the maintainer's recorded acceptance, and
      `scripts/check-traceability.sh` passes.
- [ ] Given the generated OpenAPI document, when it is searched for the table names of the schema
      description, Redis positions, or Icinga terms, then none is found.
- [ ] Given every resource description in the registry, when its names are searched for the table
      names of the schema description, then none is found.
- [ ] Given the router of the REST adapter, when its routes are compared with those the core
      derives from the registry plus the routes of the special operations, then they are equal,
      no route creates, changes, or deletes a tenant or a token, and none moves a node to another
      tenant.
- [ ] Given every resource type in the registry, when a token of one tenant gets, updates, or
      deletes an object of another tenant, then the request is refused with exactly the answer of
      a missing object.
- [ ] Given every resource type in the registry, when a token of one tenant lists it, then the list
      holds no object of another tenant, and its counts and totals count none.
- [ ] Given every resource type in the registry with a reference field, when a token writes an
      object whose reference names an object of another tenant, then the request is refused with
      exactly the answer of a reference to a missing object, and nothing changes.
- [ ] Given every writable resource type in the registry, when a token creates an object, then it
      takes the token's tenant; and when an update names another tenant or another parent, then
      neither changes.
- [ ] Given the hub's registry, when the bindings of its types are read, then only the types of
      [API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md) declare the
      shared binding; and given the shared type of the core's own test registry, which that check
      exempts, when a token of any tenant reads and references it, then it succeeds, and a write by
      any token is refused.
- [ ] Given every resource type in the registry with a reference field and an object whose stored
      reference names an object without a tenant, when a token of the object's tenant, not the
      default tenant, updates the object with a request that does not name that field, then the
      update is stored and the field stays as stored; and when it writes that field with the same
      reference, then it is refused with the answer of a reference to a missing object.
- [ ] Given every resource type in the registry, when a token without the role its description
      names for the operation calls it, then the request is refused.
- [ ] Given the writable resource type the core's tests register, when a token writes an object
      that breaks a validation rule of its description, then the request is refused and nothing
      changes; and a valid create, update, and delete shows each state in a get.
- [ ] Given a resource type whose description offers only list and get, when a token sends a
      create, an update, or a delete, then the request is refused, and the OpenAPI document offers
      no such operation for it.
- [ ] Given every resource type in the registry, when the OpenAPI document is generated, then it
      describes the type's fields, filters, and operations as its description names them.
- [ ] Given a list with a filter and a page size, when a token of a tenant requests it, then it
      receives the matching objects of its tenant, page by page, each once.
- [ ] Given nodes, targets, and inventory without a tenant, when a token of the default tenant
      lists them, then it receives them, and a token of another tenant does not.
- [ ] Given a request without a token, with an unknown token, or with a revoked token, when it
      arrives, then it is refused.
- [ ] Given a running hub, when the command creates, renames, lists, and deletes an empty tenant,
      then each takes effect over the admin socket; and a tenant that holds an object is not
      deleted.
- [ ] Given a token issued by the command, when the token file is searched for it, then it is not
      found in plain text, and no log holds it.
- [ ] Given an issued token, when the SQLite database file is replaced by another, then the token
      still authorises its requests, and the token file has mode 0600.
- [ ] Given a running hub, when the command issues or revokes a token, then it reaches the hub
      over its admin socket and opens no file of the hub itself, and a revoked token is refused at
      its next request.
- [ ] Given an issued token, when the backup command runs, then the backup holds the token file
      with mode 0600, and a hub restored from the backup authorises the token.
- [ ] Given a token of a tenant, when it lists the nodes and the inventory of a target, then it
      receives the records the hub's database holds for that tenant.
- [ ] Given the coverage table, when its test runs, then each of the 39 tables of
      `schema/php-hub/central-schema.md` has a row that names a resource type, a special operation,
      the reason why the module never reaches it, a named gap, or an open ticket of this plan.
- [ ] Given a row of a table the module writes that names a read-only type, when the test runs,
      then it fails.
- [ ] Given a row whose binding does not fit the tenant column or the parent column of its table,
      when the test runs, then it fails.
- [ ] Given a row of a table without a tenant column that maps to a field of a type bound to a
      tenant, its own or through a parent, and names a linking column of the central schema, when
      the test runs, then it passes; and given such a row with a linking column the schema lacks,
      or a field of a shared type, then it fails.
- [ ] Given a row in the class of gaps across tenants whose access the extract records as limited
      to one tenant, when the test runs, then it fails.
- [ ] Given a row in the class of gaps across tenants whose access reaches only tables without
      tenants, when the test runs, then it fails; and given such a row whose access reaches a table
      that maps to a field of a type bound to a tenant, then it passes.
- [ ] Given the coverage table, when its test compares it with the recorded extract of the module
      at the analysed commit, then it holds a row for each method of `RestApiMethods.php`, each
      Grafana endpoint, and each call of the compat RPC, and each table the extract names is
      mapped with the kind of its accesses.
- [ ] Given the REST adapter's crate, when its source is searched for the coverage table, the
      extract, or an Icinga term, then none is found.
- [ ] Given a row that names a ticket whose file is gone and no resource type, special operation,
      table the module never reaches, or accepted gap, when the test runs, then it fails.
- [ ] Given each access across tenants in the recorded extract, when the coverage table's test
      runs, then its row is a gap with its reason that names the class of gaps across tenants, and
      a row of an access that manages tenants or tokens names the hub's command.

## Read first

- Touches: `crates/imedge-adapter-rest/` (new), `crates/imedge-contract-tests/` (the coverage table,
  the extract, and their test), `crates/imedge-hub/`, `crates/imedge-app/`, the
  SQLite adapter's crate, `Cargo.toml`, `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- [API-versioned-rest-management](../../adr/API-versioned-rest-management.md) (whole),
  SEC-rest-tokens-per-tenant, OPS-crates-chosen-per-port §7.
- `docs/SPECIFICATION.md`, G-7 and *Threats & Forbidden Actions*: a REST client of another tenant.
- `docs/reference/README.md`, the commit of `icingaweb2-module-imedge`;
  `docs/reference/de/analyse.md` on the module's accesses; `schema/php-hub/central-schema.md`,
  *Areas*.
- Glossary: **Management port**, **Tenant**, **Default tenant**, **Admin socket**, **Inventory
  record**, **Resource type**, **Tenant binding**, **Special operation**, **Coverage table**.
- The golden path: the management port of the node in `crates/imedge-app/src/management.rs`, which
  the compat RPC already calls.
- The seam: the generic core against the management port with a fake repository, its isolation
  tests over the registry; the hub as a process for the command of tenants and tokens; the test of
  the coverage table.

## Blocked by

- docs/plan/hub/04-change-streams-over-the-hub-link.md
- docs/plan/hub/05-hub-ingest-benchmark.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, the search of the OpenAPI document, the routes, the isolation
  over the registry, and the coverage table among them.
- The scope is a new adapter with its generic core and its wiring in the hub; a wrong result costs
  one revert of the ticket's commits on the `feat/` branch.
- It touches tenant isolation and tokens, which that ADR's clause 8 lets run unattended; the review
  checks it against the threats of the specification. It decides no ADR (clause 12). The
  maintainer accepted the gaps across tenants as a class on 2026-12-01, so the session names each
  with its reason and the class, and asks no acceptance for it. Any other gap is the maintainer's
  to accept, so the session accepts none itself. The status flips carry the maintainer's recorded
  acceptance: of 2026-11-30 for SEC-rest-tokens-per-tenant, and of the revision of 2026-12-01 for
  API-versioned-rest-management. The human's merge of the `feat/` branch lands them.
- The class of gaps across tenants skips the maintainer, so the review checks every row of that
  class against the recorded extract, at its file and line, besides the test.
- The ticket waits for the maintainer's review of the revision of 2026-12-01 of
  API-versioned-rest-management. The maintainer's merge to `main` of the plan's pull request that
  carries the revision is that review. Stop before any code when the revision is not on `main`,
  or when the maintainer has asked for changes to it that are not yet in the ADR.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a refused request that passes, a token found in the token file, or a
  table or an access of the module missing from the coverage table. A defect of the core shows
  for every registered type at once. The criteria prove it right.
- Stop when an access that does not cross tenants fits no resource type, no special operation, and
  no named ticket. The session then completes the table, marks each such access as a proposed gap
  with its reason, and hands the list of proposed gaps to the maintainer. The maintainer accepts
  each gap or names a ticket for it.
- Stop also when a rule of the module cannot be stated in a resource description and needs an
  extension or a special operation the ADR does not list
  ([API-versioned-rest-management §24](../../adr/API-versioned-rest-management.md)); the session
  then hands the rule to the maintainer.
- Stop also when an endpoint would need a term the interface must not name, when the module's
  accesses cannot be read from the analysed commit, or when `scripts/check-all.sh` stays red three
  times for the same cause; then leave the state here and hand off.
