# Ticket: REST replaces the JSON API and the compat calls of the Icinga Web 2 module

## What to build

An integrator who calls the JSON API of the Icinga Web 2 module today, or a script that does what
the module does over the compat RPC, finds an operation of the REST interface for each call. This
closes the coverage table of API-versioned-rest-management §6.

These are the accesses that the coverage table of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md` assigns to this ticket:

- each method of the JSON API in `application/controllers/RestApiMethods.php` of
  `icingaweb2-module-imedge`, which a bearer token guards today;
- each call of the compat RPC the module makes that no other ticket covers, such as `snmp.*` and
  `inventory.shipConfig*`.

A call that reaches an edge node uses the typed operations of
`docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md` over the hub link. A call whose
effect the hub now takes itself, such as `inventory.shipConfig*` after a write, may be a gap with
that reason, which the maintainer accepts (API-versioned-rest-management §7). The REST interface
names no PHP method and no Icinga term (API-versioned-rest-management §2).

The compat RPC on the hub's local socket is `docs/plan/hub/19-icinga-web-2-through-the-hub.md`, not
this ticket.

## Acceptance criteria

- [ ] Given each method of `RestApiMethods.php` at the analysed commit, when the coverage table's
      test runs, then the method's row names an operation of the REST interface or an accepted gap.
- [ ] Given each compat call of the module assigned to this ticket, when the coverage table's test
      runs, then its row names an operation of the REST interface or an accepted gap.
- [ ] Given an edge node linked to the hub, when a token calls the REST operation that replaces an
      `snmp.*` call, then the node answers it over the hub link, and a token of another tenant is
      refused.
- [ ] Given the generated OpenAPI document, when it is searched for the forbidden terms and the
      method names of the compat RPC, then none is found.
- [ ] Given the coverage table, when its test runs, then no row names a ticket of this plan.

## Read first

- Touches: `crates/imedge-adapter-rest/`, `crates/imedge-app/`, `crates/imedge-hub/`,
  `crates/imedge-adapter-node-link/`, `docs/ARCHITECTURE.md`
- API-versioned-rest-management (whole), SEC-rest-tokens-per-tenant, API-hub-node-protocol §9,
  API-icinga-via-compat-adapter.
- `docs/reference/README.md`, the commit of `icingaweb2-module-imedge`;
  `docs/reference/de/analyse.md` on its JSON API.
- The coverage table of `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`, its rows that name
  this ticket.
- Glossary: **Management port**, **Tenant**, **Hub link**.
- The golden path: the calls to edge nodes of
  `docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md`.
- The seam: the REST adapter against the management port with a fake hub link; the hub and an edge
  node as processes for one call over the hub link; the test of the coverage table.

## Blocked by

- docs/plan/hub/24-rest-classification-discovery-rules-and-reference-data.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, the coverage table's test among them.
- The scope is the REST operations that replace the module's JSON API and compat calls; a wrong
  result costs one revert of the ticket's commits on the `feat/` branch.
- It touches tenant isolation and the calls to edge nodes, which that ADR's clause 8 lets run
  unattended; the review checks it against the threats of the specification. It decides no ADR
  (clause 12). A gap in the coverage table is the maintainer's to accept, so the session accepts
  none itself.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a refused request that passes, or a row that still names a ticket. The
  criteria prove it right.
- Stop when a call fits no operation: the session marks it as a proposed gap with its reason and
  hands the list to the maintainer. Stop also when a method of the JSON API cannot be read from the
  analysed commit, or when `scripts/check-all.sh` stays red three times for the same cause; then
  leave the state here and hand off.
