# Ticket: The hub reads the trap streams of its edge nodes, forwards each trap to Icinga, and offers them over REST

## What to build

The hub half of G-10. An operator sees the SNMP traps of a target in Icinga and over REST.

Each edge node offers the traps it keeps, from `docs/plan/hub/12-traps-received-on-the-edge.md`, as
its trap stream over the hub link, read as the change stream is read (API-hub-node-protocol §7). It
offers that stream only to the hub it follows. A hub it does not follow gets the defined refusal
when it asks for it. The node holds the traps while the hub is unreachable, within the bound of its
store. The hub sends each trap to the Icinga API as an event of the host that matches the target,
through the Icinga API client of `docs/plan/hub/10-icinga-performance-data-into-rrd.md`. The REST
adapter lists the recent traps of a target for a token of the target's tenant. The trap is a
read-only resource type of the generic core of
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md`, a description with its tests, not a special
operation ([API-versioned-rest-management §20](../../adr/API-versioned-rest-management.md)). A trap
carries no tenant, so it is bound through its target as parent
([API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md)).

The hub's queue while the Icinga API is down has a concrete bound. The hub holds in memory at most
one answer of each node's trap stream, at most 16 MiB, and asks for the next position only once the
Icinga API took every trap up to it. So the traps beyond that answer stay on the edge node and are
acknowledged nowhere. While the API is down, nothing is lost as long as the edge node keeps the
trap: at most its bound per target, 1,000 by default, and 72 hours, the trap stream's own retention
rule (API-hub-node-protocol §7).

The hub delivers each trap to the Icinga API at least once. A crash after the API took a trap and
before the hub stored the position sends that trap again. So each event carries the trap's stable
identifier: the node UUID and the trap's position in that node's trap stream. A consumer drops a
duplicate by that identifier. The hub's own trap store and REST hold each trap once.

The session chooses the action of the Icinga API that carries the event and the field that carries
the identifier. It records them in the architecture overview. The hub finds a target's Icinga host
by the match of `docs/plan/hub/10-icinga-performance-data-into-rrd.md`.

## Acceptance criteria

- [ ] Given a received trap and a running hub, when the hub reads the trap stream, then a test
      double of the Icinga API receives one event for the matching host.
- [ ] Given a hub that is unreachable, when traps arrive at the edge node, then the node keeps them
      and the hub forwards each once it returns, none lost, and its trap store holds none twice.
- [ ] Given an edge node and a Rust hub it does not follow, by the setting of
      `docs/plan/hub/04-change-streams-over-the-hub-link.md`, when that hub asks for the trap
      stream, then it gets the defined refusal, and the node keeps its traps.
- [ ] Given the Icinga API unreachable for ten minutes while traps arrive, when it returns, then the
      test double receives each trap the edge node still keeps at least once, and the hub's memory
      held at most one answer per node in between.
- [ ] Given a hub killed after the Icinga API took a trap and before the hub stored its position,
      when the hub restarts, then the test double receives that trap again with the same
      identifier, and the hub's trap store and REST hold it once.
- [ ] Given a forwarded trap, when the test double receives its event, then the event carries the
      node UUID and the trap's position.
- [ ] Given the Icinga API unreachable, when the hub reads, then it asks for no position above the
      last trap the API took.
- [ ] Given Icinga 2 in a rootless Podman container that the tests start and a host that matches a
      target, when a trap of that target arrives, then the chosen action of the Icinga API records
      the event on that host, with the node UUID and the trap's position.
- [ ] Given two tenants, when a token of one requests the traps of a target of the other, then the
      request is refused.
- [ ] Given a token of the target's tenant, when it lists the target's traps, then it receives them
      newest first, and the OpenAPI document names no Icinga term.

## Read first

- Touches: `crates/imedge-link/`, `crates/imedge-adapter-hub-link/`,
  `crates/imedge-adapter-node-link/`, `crates/imedge-hub/`, `crates/imedge-adapter-icinga/`,
  `crates/imedge-adapter-rest/`, `crates/imedge-app/`, `crates/imedge-node/`, `docs/ARCHITECTURE.md`
- G-10 of `docs/SPECIFICATION.md`.
- API-hub-node-protocol §7, API-versioned-rest-management, SEC-rest-tokens-per-tenant,
  SEC-mtls-node-identity-roles §4, DAT-embedded-store-replaces-redis.
- Glossary: **Target**, **Tenant**, and the term for a trap that
  `docs/plan/hub/12-traps-received-on-the-edge.md` added; the hub link.
- The golden path: the change stream over the hub link of
  `docs/plan/hub/04-change-streams-over-the-hub-link.md`, the Icinga API client of
  `docs/plan/hub/10-icinga-performance-data-into-rrd.md`, and the REST adapter.
- The seam: the hub and an edge node as processes over the hub link, a test double of the Icinga
  API in unit tests, Icinga 2 in a rootless Podman container the tests start for the integration
  criterion, and the REST adapter's tests.

## Blocked by

- docs/plan/hub/12-traps-received-on-the-edge.md
- docs/plan/hub/10-icinga-performance-data-into-rrd.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, against a test double of the Icinga API and, for the integration
  criterion, against Icinga 2 in a rootless Podman container.
- The scope is the trap stream, its forwarding, and one REST endpoint; a wrong result costs one
  revert of the ticket's commits on the `feat/` branch.
- It touches the hub link and tenant isolation, which that ADR's clause 8 lets run unattended; the
  review checks it against the threats of the specification. It decides no ADR and changes no
  specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate, the hub link's crates, and `docs/ARCHITECTURE.md` with the tickets around it.
- A wrong result shows as a lost event at the test double, an event without its identifier, or a
  trap held twice in the hub's trap store or over REST. The criteria prove it right.
- Stop when the forwarding needs a change of API-hub-node-protocol, when Icinga 2 does not run as a
  rootless Podman container the tests start, or when `scripts/check-all.sh` stays red three times
  for the same cause; then leave the state here and hand off.
