# Ticket: Icinga Web 2 reaches the edge nodes through the hub's local socket in MySQL mode

## What to build

An Icinga Web 2 user keeps using the module on the hub host once the Rust hub runs there in MySQL
mode: its views, its graphs of edge nodes and of Icinga checks, and its target forms work as they
do with the PHP hub's node.

The hub serves the compat RPC on the local socket (API-icinga-via-compat-adapter). The compat RPC
calls only the management port. A call that names an edge node as its routing target goes on to
that node over the hub link as the typed operation of
`docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md`, with the local socket as its
origin; no JSON-RPC travels over the hub link. A call that names the hub's own metric store is
answered from the metric store of `docs/plan/hub/10-icinga-performance-data-into-rrd.md`. The calls
`inventory.shipConfigForConnectedPeers` and `inventory.shipConfigForLocalFeatures`, which the module
makes after it stores a target, start the distribution of
`docs/plan/hub/18-configuration-from-mysql.md` at once.

The compatibility contract suite runs against the hub's local socket (Q-5). The session lists each
case with its outcome in the architecture overview. These are expected:

- the cases of `node.*` that name the hub, and `methods`, pass with the hub's own answers;
- the cases of `snmp.*`, and those of `node.*` that name an edge node, pass through the hub link;
- the cases of `rrd.*`, `metricStore.*`, and `metrics.getStores` pass, whether they name an edge
  node's metric store or the hub's own;
- the two `inventory.shipConfig*` cases pass;
- `node.getDbStream` and `node.streamDbChanges` pass where ARC-php-schema-in-shared-crate lets the
  hub's local socket answer in the PHP hub's tables, and are deviations with that reason otherwise;
- the two `peer-link*` cases are deviations: they record a peer link of the PHP mesh, which the hub
  does not have.

Every other deviation needs its reason and the PHP node's response, and the maintainer's
acceptance.

The ADR on the hub's service account and local sockets, decision 6 of the spec's *ADR impact*,
decides which program serves the local socket on an all-in-one host, where both run, and whether
the hub serves a local socket at all in the default mode. It is proposed as
[API-mysql-hub-serves-local-socket](../../adr/API-mysql-hub-serves-local-socket.md). This ticket
builds the local socket on it.

A hub in MySQL mode serves no REST interface
([API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md)), so the module's
JSON API and its Grafana endpoints stay the module's own there. Each compat call this ticket serves
fills nothing of the REST coverage table. That table names the resource type or the special
operation that replaces each of the module's calls, which the REST tickets up to
`docs/plan/hub/25-rest-json-api-and-compat-calls-of-the-module.md` built.

## Acceptance criteria

- [ ] Given the hub's local socket in MySQL mode with an edge node linked, when the compatibility
      contract suite runs against it, then every case passes except those the architecture overview
      lists as deviations with their reasons, and the list holds no case but those above.
- [ ] Given an edge node connected to the hub, when a call on the hub's socket names that node as
      its routing target, then the node answers it, as `node.getName` and a graph of one of its RRD
      files show.
- [ ] Given a call on the hub's socket that names the hub's own metric store, when it arrives, then
      the hub answers it from that store.
- [ ] Given a target stored through the module's form, when the module calls
      `inventory.shipConfigForConnectedPeers`, then the target's edge node receives it within
      5 seconds.
- [ ] Given a routing target the hub does not know, when a call names it, then the hub answers with
      the error the contract records.
- [ ] Given Icinga Web 2 of `bench/icingaweb2.sh` on the hub host, when a script stores and deletes
      a target through the form, and opens a graph of an edge node, then each step works.
- [ ] Given Icinga Web 2 of `bench/icingaweb2.sh` on the hub host, when the module's discovery
      command stores a target and the form deletes it, then the edge node receives the stored target
      and drops the deleted one.
- [ ] Given an all-in-one host, when both programs start, then the local socket is served as the
      API-mysql-hub-serves-local-socket says, and the other program does not fail on it.
- [ ] Given the packaging of a hub host, when it installs, then the group `imedge-web` exists
      with the web server's user as its only member, `/usr/lib/tmpfiles.d/imedge-edge.conf`
      creates `/run/imedge-edge`, and `scripts/check-install.sh` asserts both
      (API-mysql-hub-serves-local-socket §5, §6).
- [ ] Given the hub's socket owned by the group `imedge-web`, when a process of the edge's user
      `imedge` connects, then it is refused, and the web server's user is served
      (API-mysql-hub-serves-local-socket §5).

## Read first

- Touches: `crates/imedge-hub/`, `crates/imedge-adapter-compat/`, `crates/imedge-app/`,
  `crates/imedge-contract-tests/`, `bench/icingaweb2.sh`, `packaging/`,
  `scripts/check-install.sh`, `docs/ARCHITECTURE.md`
- API-icinga-via-compat-adapter, API-hub-node-protocol §9, ARC-roles-by-composition §2 and §3,
  ARC-php-hub-rows-in-adapter, *Out of scope*, ARC-php-schema-in-shared-crate, and
  API-mysql-hub-serves-local-socket.
- `crates/imedge-contract-tests/cases/`, the two cases of the ship calls.
- Glossary: **Compat RPC**, **Routing target**, **Compatibility contract**, **Contract case**.
- The golden path: how the edge's composition crate serves the compat RPC (`serve_compat`), as
  `docs/ARCHITECTURE.md` describes it under `imedge-node`.
- The seam: the contract suite against the hub's socket; the hub and an edge node as processes;
  Icinga Web 2 driven over HTTP.

## Blocked by

- docs/plan/hub/18-configuration-from-mysql.md
- docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md
- docs/plan/hub/10-icinga-performance-data-into-rrd.md
- docs/plan/hub/25-rest-json-api-and-compat-calls-of-the-module.md

## Mode

with the human: any further deviation from the contract is the maintainer's to accept.
