# Ticket: Join a mesh of PHP nodes with verified identity and roles

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

An operator adds a Rust node to a mesh of PHP nodes. It connects in both directions, routes over
several hops, and answers remote procedure calls. Peer links check the node UUID and the roles in
the certificate; a transition mode accepts PHP certificates as peer only and stays on through
step 1.

The link to the PHP hub, its wire format and routing, the trust in the RSA CA of the PHP hub, and
the transition mode belong to `crates/imedge-adapter-php-hub/`, as
[ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md) decides. The checks of node
UUID, roles, and CA that hold no PHP specifics belong to `crates/imedge-adapter-pki/`, which the hub
of step 2 reuses. New keys are ECDSA, and the existing RSA CA of the PHP hub keeps signing. A Rust
node receives its certificate from that CA through the PHP node's certificate commands, which the
command line keeps. Enrollment with a one-time token belongs to the CA of step 2.

The tracer bullet ticket already connects a Rust node to the PHP hub and exchanges one call; this
ticket builds the rest on it.

## Acceptance criteria

- [ ] Given a mesh of two PHP nodes, when the Rust node connects out and is connected to, then
      remote procedure calls succeed in both directions.
- [ ] Given three nodes in a line, when the first calls the third, then the call is routed over two
      hops.
- [ ] Given a Rust node whose certificate the PHP CA signed through the certificate commands, when
      it connects to a PHP hub, then the link is accepted in both directions.
- [ ] Given a certificate without a role, when its holder calls an administrative method, then the
      call is refused.
- [ ] Given a certificate of a foreign CA or with a wrong UUID, when it connects, then the
      connection is refused.
- [ ] Given the transition mode off, when a PHP certificate without UUID connects, then the
      connection is refused.

## Read first

- Touches: `crates/imedge-adapter-php-hub/`, `crates/imedge-adapter-pki/`, `crates/imedge-app/`,
  `crates/imedge-node/`
- [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md).
- Glossary: **Peer link**, **Node certificate**, **Certificate role**, **Mixed operation**.
- The protocol description and the codec of the mesh protocol ticket.

## Blocked by

- docs/plan/rust-migration/24-hub-link-tracer-bullet.md
- docs/plan/rust-migration/25-bgp4v2-and-vrf.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks it against the threats of the specification.
