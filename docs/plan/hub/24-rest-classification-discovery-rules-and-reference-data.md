# Ticket: REST covers the classification, discovery rules, and reference data of the module

## What to build

An integrator reads and writes over REST the rest of what the Icinga Web 2 module keeps in the
central database: tenants, lifecycles, environments, discovery rules and candidates, the health of
targets, the entries of RRD files, the reference data, and the state of the hub process. A token of
the role `read` reads them for its tenant, and a token of the role `admin` writes what the module
writes.
These are the reads and writes that the coverage table of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md` assigns to this ticket. They span the areas
*Tenants and classification*, *Targets, credentials, discovery* (beyond the targets and credentials
of `docs/plan/hub/07-rest-writes-targets-and-credentials.md`), *RRD files*, *Reference data*, and
*The hub process* of `schema/php-hub/central-schema.md`. The five default lifecycles and the three
default environments have no tenant, so they belong to the default tenant. The interface names no
table of the PHP hub and no Icinga term (API-versioned-rest-management §2).

## Acceptance criteria

- [ ] Given a token of the role `admin`, when it creates, changes, and deletes a lifecycle, an
      environment, and a discovery rule of its tenant, then a read over REST shows each state.
- [ ] Given a token of the default tenant, when it reads the lifecycles and environments, then it
      receives the five default lifecycles and the three default environments.
- [ ] Given a default lifecycle or environment that is not configurable, when a token writes it,
      then the request is refused and nothing changes.
- [ ] Given two tenants, when a token of one reads or writes a discovery rule or candidate of the
      other, then the request is refused, and the answer does not tell whether the item exists.
- [ ] Given a lookup of the reference data, such as the vendor of a MAC address block, when a token
      requests it, then it receives the answer the module shows.
- [ ] Given the generated OpenAPI document, when it is searched for the forbidden terms, then none
      is found.
- [ ] Given the coverage table, when its test runs, then no row names this ticket, and each access
      of these areas names an operation or an accepted gap.

## Read first

- Touches: `crates/imedge-adapter-rest/`, the SQLite adapter's crate, `crates/imedge-app/`,
  `crates/imedge-domain/`, `crates/imedge-hub/`, `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- API-versioned-rest-management §2, §3, §6, §9, SEC-rest-tokens-per-tenant,
  DAT-central-store-own-schema §7.
- `schema/php-hub/central-schema.md`, the areas named above.
- The coverage table of `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`, its rows that name
  this ticket.
- Glossary: **Tenant**, **Default tenant**, **Target**, **Management port**.
- The golden path: the REST endpoints of `docs/plan/hub/23-rest-places-racks-and-devices.md`.
- The seam: the REST adapter with the SQLite adapter against a database file; the test of the
  coverage table.

## Blocked by

- docs/plan/hub/23-rest-places-racks-and-devices.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, the search of the OpenAPI document and the coverage table among
  them.
- The scope is the operations of the areas named above and their REST endpoints; a wrong result
  costs one revert of the ticket's commits on the `feat/` branch.
- It touches tenant isolation, which that ADR's clause 8 lets run unattended; the review checks it
  against the threats of the specification. It decides no ADR (clause 12). A gap in the coverage
  table is the maintainer's to accept, so the session accepts none itself.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a refused request that passes, or a row of the coverage table that still
  names this ticket. The criteria prove it right.
- Stop when an access of these areas fits no operation: the session marks it as a proposed gap with
  its reason and hands the list to the maintainer. Stop also when `scripts/check-all.sh` stays red
  three times for the same cause; then leave the state here and hand off.
