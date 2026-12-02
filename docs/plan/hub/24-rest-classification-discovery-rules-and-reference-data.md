# Ticket: REST registers the discovery, the RRD files, and the reference data of the module, and the hub's command changes the shared defaults

## What to build

An integrator reads and writes over REST the rest of what the Icinga Web 2 module keeps in the
central database: discovery rules and candidates, the health of targets, the entries of RRD files,
and the reference data. The hub's administrator creates and changes the shared lifecycles and
environments and moves a node to another tenant with the hub's command. A token reads for its
tenant with the role its description names for reading, and writes what the module writes with the
role its description names for writing.

By the maintainer's decision of 2026-12-01, each of these object types is a resource description
with its tests, registered in the generic core of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`
([API-versioned-rest-management §13](../../adr/API-versioned-rest-management.md) and
[API-versioned-rest-management §20](../../adr/API-versioned-rest-management.md)). This ticket adds
no REST handler of its own.

These are the tables that the coverage table assigns to this ticket, from the areas *Nodes and
their change streams*, *Tenants and classification*, *Targets, credentials, discovery* (beyond
`docs/plan/hub/07-rest-writes-targets-and-credentials.md`), *RRD files*, *Reference data*, and
*The hub process* of `schema/php-hub/central-schema.md`. Each table fits a tenant binding of
[API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md), as
[API-versioned-rest-management §16](../../adr/API-versioned-rest-management.md) asks:

- **discovery rules and candidates** carry a tenant column, so each is bound to its own tenant. A
  candidate names its rule, its node, and its credential as reference fields. The selection of the
  distribution reads the credentials of a node's candidates, so the type of candidates declares
  the distribution hook
  ([API-versioned-rest-management §22](../../adr/API-versioned-rest-management.md)). The name of
  a discovery rule is unique among the rules of its tenant, compared regardless of case, as the
  names of credentials are, by the maintainer's decisions 31 and 32 of 2026-12-02;
- **the health of a target** carries no tenant and is bound through its target as parent; it is
  read-only;
- **the entries of RRD files** carry no tenant in the central schema. An entry is bound through
  the target it measures as parent. Only an entry that never had a target belongs to the default
  tenant, such as one of Icinga performance data of a host that matches no target, by the
  maintainer's decision of 2026-12-01. The table of RRD files has no foreign key to targets, and
  an entry stays when its target is deleted. So an entry whose subject names no target today may
  be one of another tenant's deleted target, which the default tenant must never reach
  ([API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md)):
  - this ticket makes the writer of the change streams record the tenant of each entry when the
    entry first arrives: the tenant of its target at that time. An entry without a target, such
    as a new file of a target the hub already deleted, gets no recorded tenant, by the
    maintainer's decision of 2026-12-01. The writer uses the recorded tenant of the hub's own
    schema that `docs/plan/hub/10-icinga-performance-data-into-rrd.md` adds for the files of the
    hub's own receivers. The hub keeps that tenant when the target is deleted or its Icinga host
    stops matching, and REST reaches the entry by it. For an entry stored before this ticket, the
    migration records the tenant of its target, if it names one, and no tenant otherwise;
  - the generic core gives an entry without a recorded tenant to no token. Such entries are
    those of the import that the hub cannot show never had a target, those a change stream
    reports without a target, and those stored before this ticket without a target.
  The definitions of its archives and data sources become fields of the entry: each table names
  the column that links it to the entry's table, such as the entry's column of its archive set
  ([API-versioned-rest-management §16](../../adr/API-versioned-rest-management.md)). All of them
  are read-only, since the change streams write them;
- **the reference data**, such as the vendors of MAC address blocks, is shared and read-only for
  tenants ([API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md));
- **tenants** are managed by the hub's command of
  `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md` alone
  ([API-versioned-rest-management §5](../../adr/API-versioned-rest-management.md)). Each access
  of the module to the table of tenants is a gap whose row names that command. One across tenants
  names the class of gaps across tenants, which the maintainer accepted on 2026-12-01
  ([API-versioned-rest-management §10](../../adr/API-versioned-rest-management.md)); any other is
  a proposed gap;
- **the hub process**: the hub alone writes the record of its migrations and of its processes. A
  read of them by the module is hub-wide, not of one tenant, and no shared binding allows it. So
  each such table is either one the module never reaches, with the reason, or a proposed gap;
- **the change streams of nodes**: the hub alone writes the positions and the history of each
  table of a node's change stream. Each such table is one the module never reaches, with the
  reason, or a proposed gap.

The five default lifecycles and the three default environments are shared, by the maintainer's
decision of 2026-12-01, and `docs/plan/hub/07-rest-writes-targets-and-credentials.md` registers
them read-only for tenants. Only the hub's administrator creates and changes shared lifecycles and
environments; a token of the default tenant creates only its own
([API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md)). This ticket
adds that to the hub's command over the admin socket: it changes a shared lifecycle or
environment, and it creates one. The command refuses to create or rename a shared lifecycle or
environment with a name that one of any tenant already holds, compared regardless of case, and its
refusal names the conflicting object and its tenant, by the maintainer's decision 34 of
2026-12-02. Moving a node to another tenant is a command of the hub over the admin socket, not
REST, by the maintainer's decision of 2026-12-01
([API-versioned-rest-management §5](../../adr/API-versioned-rest-management.md)); this ticket adds
it. The move must handle the references the old tenant's objects hold to the node, such as a
target that the node polls, since the move would make each of them a reference across tenants.
Each such write of the command passes the point of the distribution, as a write over REST does
([API-versioned-rest-management §22](../../adr/API-versioned-rest-management.md)).
Today only REST calls `Distribution::changed` after its commit, so the command that moves a node
and the command that changes a shared lifecycle must call it too, or the edge nodes keep a stale
assignment until an unrelated write (the review of ticket 08, lesser finding 6).

## Acceptance criteria

- [ ] Given a token of the role that writes them, when it creates, changes, and deletes a discovery
      rule of its tenant, then a read over REST shows each state.
- [ ] Given a discovery rule or candidate that names a credential or a node of another tenant, when
      a token writes it, then the request is refused with the answer of a reference to a missing
      object, and nothing changes.
- [ ] Given every type this ticket registers, when the isolation tests of the generic core run,
      then they cover it: a token of one tenant gets, lists, updates, or deletes no object of
      another tenant, and the answer is exactly that of a missing object.
- [ ] Given a lookup of the reference data, such as the vendor of a MAC address block, when a token
      of any tenant requests it, then it receives the answer the module shows; and a write of it by
      any token is refused.
- [ ] Given RRD file entries of targets of two tenants, when a token of one lists them, then it
      receives those of its tenant's targets only.
- [ ] Given an RRD file entry that never had a target, such as one of the performance data of an
      Icinga host that matches no target, when a token of the default tenant and a token of another
      tenant list the entries, then the first receives it and the second does not.
- [ ] Given an RRD file entry of a target of tenant A, when the target is deleted, then a token of
      the default tenant neither lists the entry nor reads its measurements, and a token of tenant
      A still does.
- [ ] Given a target of tenant A deleted on the hub, when its node's change stream afterwards
      reports a new RRD file entry of it, then no token lists that entry or reads its
      measurements.
- [ ] Given an RRD file entry without a recorded tenant whose target of tenant A is deleted, when
      any token lists the entries or reads measurements, then none receives it.
- [ ] Given entries of deleted targets of every tenant other than the default tenant, with and
      without a recorded tenant, when a token of the default tenant lists the entries and reads
      their measurements, then it receives none of them.
- [ ] Given the archives and data sources of RRD files, when the coverage table's test runs, then
      each of their tables maps to a field of the RRD file type and names the column that links it.
- [ ] Given a running hub, when the hub's command changes the flag of monitoring of a shared default
      lifecycle, then a token of every tenant reads the change, and the point of the distribution
      receives it once.
- [ ] Given a running hub, when the hub's command creates a shared lifecycle and a shared
      environment, then a token of every tenant reads and references them, and a write of them by
      any token is refused.
- [ ] Given a lifecycle of tenant A named `Burn-in`, when the hub's command creates or renames a
      shared lifecycle to `burn-in`, then it refuses, names that lifecycle and tenant A, and
      changes nothing.
- [ ] Given a running hub, when the hub's command moves a node to another tenant, then a token of
      the new tenant reads the node, a token of the old one does not, and the point of the
      distribution receives the change once.
- [ ] Given a discovery candidate, when a token creates, changes, or deletes it, then the point of
      the distribution receives the change once.
- [ ] Given the types the configuration source names, when the test compares them with the
      registry, then each of them is registered and declares the distribution hook.
- [ ] Given the router of the REST adapter, when its routes are compared with those the core
      derives from the registry plus the routes of the special operations, then they are equal,
      and no route changes a tenant, a token, a shared object, or the tenant of a node.
- [ ] Given the generated OpenAPI document and the names of every description, when they are
      searched for the forbidden terms and the table names of the schema description, then none is
      found.
- [ ] Given the coverage table, when its test runs, then no row names this ticket; each table of
      these areas maps to a resource type whose binding fits its tenant column or parent column,
      to the reason why the module never reaches it, or to an accepted gap; and each table the
      module writes maps to a type that offers a write or to an accepted gap.

## Read first

- Touches: `crates/imedge-adapter-rest/`, the SQLite adapter's crate, `crates/imedge-app/`,
  `crates/imedge-domain/`, `crates/imedge-hub/`, `crates/imedge-contract-tests/`,
  `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- [API-versioned-rest-management §5](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §9](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §10](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §13](../../adr/API-versioned-rest-management.md) to
  [API-versioned-rest-management §22](../../adr/API-versioned-rest-management.md);
  SEC-rest-tokens-per-tenant, DAT-central-store-own-schema §7.
- The spec's *Tenants* and *Distribution*.
- `schema/php-hub/central-schema.md`, the areas named above.
- The coverage table of `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`, its rows that name
  this ticket.
- Glossary: **Tenant**, **Default tenant**, **Admin socket**, **Resource type**, **Tenant
  binding**, **Distribution hook**.
- The golden path: the resource descriptions of
  `docs/plan/hub/23-rest-places-racks-and-devices.md`, the lifecycles and the distribution hook of
  `docs/plan/hub/07-rest-writes-targets-and-credentials.md`, and the hub's command of tenants of
  `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`.
- The seam: the generic core with the SQLite adapter against a database file; the isolation tests
  over the registry; the hub as a process for its command; the test of the routes; the test of the
  coverage table.

## Blocked by

- docs/plan/hub/23-rest-places-racks-and-devices.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion: the isolation over the registry, the distribution hook, the
  routes, the hub's command, the search of the OpenAPI document and the descriptions, and the
  coverage table with its check of each binding.
- The scope is resource descriptions, the hub's command for the shared lifecycles and environments
  and for the move of a node, and their tests; a wrong result costs one revert of the ticket's
  commits on the `feat/` branch.
- It touches tenant isolation, which that ADR's clause 8 lets run unattended; the generic core
  already enforces it, and the coverage table's test checks each binding against the central
  schema. It decides no ADR (clause 12). The maintainer accepted the gaps across tenants as a
  class on 2026-12-01, so the session names each with its reason and the class. Any other gap in
  the coverage table is the maintainer's to accept, so the session accepts none itself.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a refused request that passes, a binding the coverage test refuses, a
  write that misses the point of the distribution, an RRD file of a deleted target that a token of
  the default tenant reaches, or a row that still names this ticket. The
  criteria prove it right.
- The class of gaps across tenants skips the maintainer, so the review checks every row of that
  class against the recorded extract of the module, at its file and line, besides the test of
  the coverage table.
- Stop when a table fits no resource type and no binding of the ADR: the session marks each as a
  proposed gap with its reason and hands the list to the maintainer. Stop also when a rule of the
  module cannot be stated in a description, since a new extension or special operation needs a
  revision of the ADR
  ([API-versioned-rest-management §24](../../adr/API-versioned-rest-management.md)). Stop also when
  `scripts/check-all.sh` stays red three times for the same cause; then leave the state here and
  hand off.
