# Ticket: Let Icinga Web 2 at the PHP hub show a Rust edge node and its graphs

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

Icinga Web 2 usually runs beside the PHP hub, not on each edge. It reaches an edge node's methods
by calls the hub forwards over its link to the node. Ticket 07 left a Rust edge answering only
the hub's own calls on that link: `node.getName` and `node.getAvailableMethods`. Its routing
answer also names no metric store. So Icinga Web 2 at the hub shows neither node views nor graphs
for a Rust edge.

The maintainer decided on 2026-11-24 that this is a step-1 ticket, to land before the shadow
operation of ticket 21. The session closes the gap in these parts:

- **Forwarded calls:** a Rust edge answers, over the hub link, the calls Icinga Web 2 forwards
  through the hub: the `node.*` methods Icinga Web 2 uses, and `rrd.*`, `metrics.*` and
  `metricStore.*`. The answers come from the same use cases as on the local socket.
  - The composition root grants these namespaces to the role the hub holds (Role::Peer). No
    adapter depends on another: the PHP-hub adapter serves namespaces it is handed, and the compat
    RPC's handlers reach it only through the composition root.
- **Metric stores:** the routing answer announces the node's metric stores, as a PHP edge does, so
  the hub routes graph requests for them to this node.
- **Error codes:** errors on the link carry PHP's positive codes, as on the local socket. This
  follows the maintainer's decision of 2026-11-24.
- **Access:** nothing beyond what the hub may do becomes reachable over the link. Administrative
  methods stay refused without their role.

## Acceptance criteria

- [ ] Given the PHP mesh of `php-mesh.py` with a Rust edge joined to the PHP hub, when the
      contract suite's `node.*`, `rrd.*`, `metrics.*` and `metricStore.*` cases are sent to the
      hub's socket with the Rust edge as `target`, then each answers as the case records, apart
      from the deviations the cases name.
- [ ] Given the Rust edge's routing answer, when the PHP hub reads it, then the hub lists the
      edge's metric stores, and a graph request for one of them reaches the edge.
- [ ] Given a peer without the role the hub holds, when it calls one of these namespaces over a
      link, then the call is refused with the code the link uses for a refused call.
- [ ] Given `crates/imedge-node/tests/architecture.rs`, when this ticket is done, then no adapter
      depends on another, and no PHP-hub name appears outside the PHP-hub adapter.

## Read first

- Touches: `crates/imedge-adapter-php-hub/`, `crates/imedge-adapter-compat/`, `crates/imedge-app/`,
  `crates/imedge-node/`, `crates/imedge-contract-tests/`
- The hand-offs of tickets 06 and 07: `.scratch/rust-migration-06-mesh-and-pki.md` and
  `.scratch/rust-migration-07-compat-node-methods.md`.
- [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md),
  [API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md),
  [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md).

## Blocked by

- docs/plan/rust-migration/07-compat-node-methods.md

## Mode

unattended. Stop and hand back if the PHP hub forwards a call shape the contract suite does not
record, or if serving these namespaces to the hub's role would expose an administrative method.
