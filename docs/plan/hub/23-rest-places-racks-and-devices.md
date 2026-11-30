# Ticket: REST reads and writes the places, racks, and devices of the Icinga Web 2 module

## What to build

An integrator reads and writes over REST what the Icinga Web 2 module keeps on places, racks, and
devices today: addresses, sites, facilities, vendors, rack and device models, racks, devices, their
maps, and their raw SVG drawings. A token of the role `read` reads them for its
tenant, and a token of the role `admin` writes them.

The hub's SQLite schema already keeps these entities and their tenant columns
(DAT-central-store-own-schema §7). This ticket adds the operations of the management port and the
REST interface on them, as `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md` built the reads of
nodes and inventory. The interface names no table of the PHP hub (API-versioned-rest-management §2).

Each operation fills the rows of the coverage table that name this ticket: the reads and writes of
the area *Places, racks, devices* of `schema/php-hub/central-schema.md`.

## Acceptance criteria

- [ ] Given a token of the role `admin`, when it creates, changes, and deletes a site, a rack, and a
      device of its tenant, then a read over REST shows each state.
- [ ] Given a device in a rack in a facility, when a token of the tenant reads the rack, then it
      receives the device with its position, as the module shows it.
- [ ] Given two tenants, when a token of one reads or writes a place, a rack, or a device of the
      other, then the request is refused, and the answer does not tell whether the item exists.
- [ ] Given a token of the role `read`, when it writes, then the request is refused.
- [ ] Given the generated OpenAPI document, when it is searched for the forbidden terms, then none
      is found.
- [ ] Given the coverage table, when its test runs, then no row names this ticket, and each access
      of the area of places, racks, and devices names an operation or an accepted gap.

## Read first

- Touches: `crates/imedge-adapter-rest/`, the SQLite adapter's crate, `crates/imedge-app/`,
  `crates/imedge-domain/`, `crates/imedge-hub/`, `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- API-versioned-rest-management §2, §3, §6, §9, SEC-rest-tokens-per-tenant,
  DAT-central-store-own-schema §7.
- `schema/php-hub/central-schema.md`, the area *Places, racks, devices*.
- The coverage table of `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`, its rows that name
  this ticket.
- Glossary: **Tenant**, **Default tenant**, **Management port**.
- The golden path: the REST reads of `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md` and the
  REST writes of `docs/plan/hub/07-rest-writes-targets-and-credentials.md`.
- The seam: the REST adapter with the SQLite adapter against a database file; the test of the
  coverage table.

## Blocked by

- docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md
- docs/plan/hub/10-icinga-performance-data-into-rrd.md
- docs/plan/hub/13-traps-forwarded-to-icinga-and-rest.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, the search of the OpenAPI document and the coverage table among
  them.
- The scope is the operations of one area of the schema and their REST endpoints; a wrong result
  costs one revert of the ticket's commits on the `feat/` branch.
- It touches tenant isolation, which that ADR's clause 8 lets run unattended; the review checks it
  against the threats of the specification. It decides no ADR (clause 12). A gap in the coverage
  table is the maintainer's to accept, so the session accepts none itself.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a refused request that passes, or a row of the coverage table that still
  names this ticket. The criteria prove it right.
- Stop when an access of the area fits no operation: the session marks it as a proposed gap with
  its reason and hands the list to the maintainer. Stop also when `scripts/check-all.sh` stays red
  three times for the same cause; then leave the state here and hand off.
