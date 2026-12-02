# Ticket: REST registers the places, racks, and devices of the Icinga Web 2 module as resource descriptions

## What to build

An integrator reads and writes over REST what the Icinga Web 2 module keeps on places, racks, and
devices today: addresses, sites, facilities, vendors, rack and device models, racks, devices, their
placements, and their raw SVG drawings. A token reads them for its tenant with the role its
description names for reading, and writes what the module writes with the role its description
names for writing.

By the maintainer's decision of 2026-12-01, each of these object types is a resource description
with its tests, registered in the generic core of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`
([API-versioned-rest-management §13](../../adr/API-versioned-rest-management.md) and
[API-versioned-rest-management §20](../../adr/API-versioned-rest-management.md)). This ticket adds
no handler of its own. The core derives each type's operations, its tenant and role checks, the
rules of its references, its validation, and its part of the OpenAPI document. The isolation tests
of the core cover each type once it is registered.

These are the tables of the area *Places, racks, devices* of `schema/php-hub/central-schema.md`,
which the coverage table assigns to this ticket. Each description states:

- the fields and their types in the interface's own names, never a table or a column of the PHP
  hub ([API-versioned-rest-management §18](../../adr/API-versioned-rest-management.md));
- the reference fields, such as the rack a device sits in, and the type each names;
- the tenant binding of
  [API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md), which fits the
  table ([API-versioned-rest-management §16](../../adr/API-versioned-rest-management.md)): each
  table of this area with a tenant column maps to a type bound to its own tenant. The place of a
  device in a rack has no tenant column, so it becomes a field of the device, or a type bound
  through the device as parent. A raw SVG drawing has no tenant column either, so it becomes a
  field of the facility, whose column of its map drawing names it. The models name no drawing:
  their column of the drawing code names code, not a stored drawing. The row of a table that maps
  to a field names the owning type and the column that links the table to it
  ([API-versioned-rest-management §16](../../adr/API-versioned-rest-management.md));
- the operations it offers, and the validation rules the module applies.

The name of a site is unique among the sites of its tenant, compared regardless of case, as the
names of credentials, lifecycles, and environments are, by the maintainer's decisions 31 and 32 of
2026-12-02.

A map table of the PHP hub may become a field of a resource type rather than a type of its own, if
the coverage table names the type that maps it.

The vendors, the rack and device models, and the addresses carry a tenant column that migration 14
added, so the rows from before tenants carry none and belong to the default tenant. A reference
names an object of the token's tenant or a shared object, and only the reference data and the
shared lifecycles and environments are shared
([API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md)). So a write of a
tenant's object that names a vendor, a model, or an address without a tenant is refused. An update
checks only the reference fields it writes, so an object that keeps such a stored reference still
takes updates of its other fields
([API-versioned-rest-management §17](../../adr/API-versioned-rest-management.md)). Whether the
module's data holds such references, and how many, is not known in this tree; the stop below hands
them to the maintainer.

The places, racks, and devices change nothing an edge node receives, so no type of this ticket
declares the distribution hook
([API-versioned-rest-management §22](../../adr/API-versioned-rest-management.md)).

## Acceptance criteria

- [ ] Given a token of the role that writes them, when it creates, changes, and deletes a site, a
      rack, and a device of its tenant, then a read over REST shows each state.
- [ ] Given a device in a rack in a facility, when a token of the tenant reads the rack, then it
      receives the device with its position, as the module shows it.
- [ ] Given a device that names a rack of another tenant, when a token writes it, then the request
      is refused with the answer of a reference to a missing object, and nothing changes.
- [ ] Given every type this ticket registers, when the isolation tests of the generic core run,
      then they cover it: a token of one tenant gets, lists, updates, or deletes no object of
      another tenant, and the answer is exactly that of a missing object.
- [ ] Given a device model of tenant A whose stored vendor has no tenant, when a token of tenant A
      renames the model without writing its vendor, then the change is stored; and when it writes
      the model naming that vendor, then the request is refused with the answer of a reference to a
      missing object.
- [ ] Given a token of the role `read`, when it writes a type of this ticket, then the request is
      refused.
- [ ] Given the router of the REST adapter, when its routes are compared with those the core
      derives from the registry plus the routes of the special operations, then they are equal.
- [ ] Given the generated OpenAPI document and the names of every description, when they are
      searched for the forbidden terms and the table names of the schema description, then none is
      found.
- [ ] Given the coverage table, when its test runs, then no row names this ticket; each table of
      the area maps to a resource type whose binding fits its tenant column or parent column, to a
      field of a type bound to a tenant whose row names the linking column, or to an accepted gap;
      and each table the module writes maps to a type that offers a write.

## Read first

- Touches: `crates/imedge-adapter-rest/`, the SQLite adapter's crate, `crates/imedge-app/`,
  `crates/imedge-domain/`, `crates/imedge-hub/`, `crates/imedge-contract-tests/`,
  `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- [API-versioned-rest-management §13](../../adr/API-versioned-rest-management.md) to
  [API-versioned-rest-management §20](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §2](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §4](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §8](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §12](../../adr/API-versioned-rest-management.md);
  SEC-rest-tokens-per-tenant, DAT-central-store-own-schema §7.
- `schema/php-hub/central-schema.md`, the area *Places, racks, devices*.
- The coverage table of `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`, its rows that name
  this ticket.
- Glossary: **Tenant**, **Default tenant**, **Resource type**, **Tenant binding**.
- The golden path: the resource descriptions of the nodes and the inventory of
  `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`, and the writable types of
  `docs/plan/hub/07-rest-writes-targets-and-credentials.md`.
- The seam: the generic core with the SQLite adapter against a database file; the isolation tests
  over the registry; the test of the routes; the test of the coverage table.

## Blocked by

- docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md
- docs/plan/hub/10-icinga-performance-data-into-rrd.md
- docs/plan/hub/13-traps-forwarded-to-icinga-and-rest.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion: the isolation over the registry, the routes, the search of the
  OpenAPI document and the descriptions, and the coverage table with its check of each binding.
- The scope is resource descriptions of one area and their tests; a wrong result costs one revert
  of the ticket's commits on the `feat/` branch.
- It touches tenant isolation, which that ADR's clause 8 lets run unattended; the generic core
  already enforces it, and the coverage table's test checks each binding against the central
  schema. It decides no ADR (clause 12). A gap in the coverage table is the maintainer's to accept,
  so the session accepts none itself.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a refused request that passes, a binding the coverage test refuses, or a
  row of the coverage table that still names this ticket. The criteria prove it right.
- Stop when a table fits no resource type and no binding of the ADR: the session marks it as a
  proposed gap with its reason and hands the list to the maintainer. Stop also when a rule of the
  module cannot be stated in a description, since a new extension or special operation needs a
  revision of the ADR
  ([API-versioned-rest-management §24](../../adr/API-versioned-rest-management.md)).
- Stop also when the module's data has an object of a tenant that references an object without a
  tenant, other than the reference data and the shared lifecycles and environments of
  [API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md): a device model
  that names a vendor without a tenant, for example. The session counts such references per table
  in the import fixture of the PHP hub's database, if there is one, or else in the module's own
  test data, and hands the case with the count found to the maintainer. It makes no such object
  shared and moves none to a tenant itself.
- Stop also when `scripts/check-all.sh` stays red three times for the same cause; then leave the
  state here and hand off.
