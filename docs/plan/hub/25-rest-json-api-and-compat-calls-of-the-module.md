# Ticket: REST replaces the JSON API and the compat calls of the Icinga Web 2 module

## What to build

An integrator who calls the JSON API of the Icinga Web 2 module today, or a script that does what
the module does over the compat RPC, finds a resource type or a special operation of the REST
interface for each call. This closes the coverage table of
[API-versioned-rest-management §8](../../adr/API-versioned-rest-management.md).

These are the rows that the coverage table of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md` assigns to this ticket:

- each method of the JSON API in `application/controllers/RestApiMethods.php` of
  `icingaweb2-module-imedge`, which a bearer token guards today;
- each call of the compat RPC the module makes, such as `snmp.*` and `inventory.shipConfig*`.

The ticket maps each of them onto what the tickets before it built. Most methods of the JSON API
read or write an object type, so their row names its resource type and the filter or operation
that answers them. A call that reaches an edge node, `snmp.*` among them, names the special
operation of the calls to edge nodes that ticket 09 built; where a call has no typed action
yet, this ticket adds that action to the special operation
([API-versioned-rest-management §23](../../adr/API-versioned-rest-management.md)). The ticket adds
no new kind of special operation and no handler for one object type
([API-versioned-rest-management §20](../../adr/API-versioned-rest-management.md)).

A call or a method that reads or writes across tenants has no REST counterpart, by the
maintainer's decision of 2026-12-01: its row is a gap with its reason that names the class of gaps
across tenants, which the maintainer accepted as a whole that day, and where it manages tenants or
tokens, the row names the hub's command that serves it
([API-versioned-rest-management §10](../../adr/API-versioned-rest-management.md)).

Ticket 09 left these rows to this ticket, each a typed action the special operations lack:
`rrd.pending`, `rrd.first`, `rrd.last`, and `rrd.calculate`, reads of a metric store beside the
series and graphs of the measurements, and `snmp.deleteDiscoveryJobResults`, which drops a
discovery job with its results.

The calls `inventory.shipConfig*` are a gap: the hub starts the distribution itself after each
write that changes what an edge node receives
([API-versioned-rest-management §22](../../adr/API-versioned-rest-management.md)), so no client
asks for it. The maintainer accepted this gap on 2026-12-01
([API-versioned-rest-management §10](../../adr/API-versioned-rest-management.md)), and
its row records that acceptance with the reason. The REST interface names no PHP method and no
Icinga term ([API-versioned-rest-management §2](../../adr/API-versioned-rest-management.md)).

The compat RPC on the hub's local socket is `docs/plan/hub/19-icinga-web-2-through-the-hub.md`, not
this ticket.

## Acceptance criteria

- [ ] Given each method of `RestApiMethods.php` at the analysed commit, when the coverage table's
      test runs, then the method's row names a resource type, a special operation, or an accepted
      gap.
- [ ] Given each compat call of the module, when the coverage table's test runs, then its row names
      a resource type, a special operation, or an accepted gap, and the rows of
      `inventory.shipConfig*` name the gap the maintainer accepted on 2026-12-01.
- [ ] Given a method of the JSON API that reads an object type, when a token calls the operation
      its row names, then it receives the data the method returns, in the interface's own shape.
- [ ] Given an edge node linked to the hub, when a token calls the REST operation that replaces an
      `snmp.*` call, then the node answers it over the hub link, and a token of another tenant is
      refused.
- [ ] Given a token of the role `read`, when it calls the REST operation that replaces an `snmp.*`
      call that changes state, then the request is refused.
- [ ] Given the router of the REST adapter, when its routes are compared with those the core
      derives from the registry plus the routes of the special operations, then they are equal.
- [ ] Given the generated OpenAPI document, when it is searched for the forbidden terms and the
      method names of the compat RPC, then none is found.
- [ ] Given the coverage table, when its test runs, then no row names a ticket of this plan.

## Read first

- Touches: `crates/imedge-adapter-rest/`, `crates/imedge-app/`, `crates/imedge-hub/`,
  `crates/imedge-adapter-node-link/`, `docs/ARCHITECTURE.md`
- [API-versioned-rest-management](../../adr/API-versioned-rest-management.md) (whole),
  SEC-rest-tokens-per-tenant, API-hub-node-protocol §9,
  API-icinga-via-compat-adapter.
- `docs/reference/README.md`, the commit of `icingaweb2-module-imedge`;
  `docs/reference/de/analyse.md` on its JSON API.
- The coverage table of `docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`, its rows that name
  this ticket.
- Glossary: **Management port**, **Tenant**, **Hub link**, **Resource type**, **Special
  operation**, **Coverage table**.
- The golden path: the calls to edge nodes of
  `docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md`.
- The seam: the REST adapter against the management port with a fake hub link; the hub and an edge
  node as processes for one call over the hub link; the test of the coverage table.

## Blocked by

- docs/plan/hub/24-rest-classification-discovery-rules-and-reference-data.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, the coverage table's test among them.
- The scope is the mapping of the module's JSON API and compat calls onto resource types and
  special operations, and the typed actions the calls to edge nodes still lack; a wrong result
  costs one revert of the ticket's commits on the `feat/` branch.
- It touches tenant isolation and the calls to edge nodes, which that ADR's clause 8 lets run
  unattended; the review checks it against the threats of the specification. It decides no ADR
  (clause 12). The maintainer accepted the gaps across tenants as a class on 2026-12-01, so the
  session names each with its reason and the class. Any other gap in the coverage table is the
  maintainer's to accept, so the session accepts none itself.
- The class of gaps across tenants skips the maintainer, so the review checks every row of that
  class against the recorded extract, at its file and line, besides the coverage table's test,
  which refuses a row of the class whose access the extract records as limited to one tenant.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a refused request that passes, or a row that still names a ticket. The
  criteria prove it right.
- Stop when a call that does not act across tenants fits no resource type and no special
  operation: the session marks it as a proposed gap with its reason and hands the list to the
  maintainer. Stop also when a method of the JSON API cannot be read from the analysed commit, or
  when `scripts/check-all.sh` stays red three times for the same cause; then leave the state here
  and hand off.
