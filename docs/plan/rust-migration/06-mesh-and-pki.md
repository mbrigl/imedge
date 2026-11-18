# Ticket: Join a mesh of PHP nodes with verified identity and roles

## What to build

An operator adds a Rust node to a mesh of PHP nodes. It connects in both directions, routes over
several hops, and answers remote procedure calls. Peer links check the node UUID and the roles in
the certificate; a transition mode accepts PHP certificates as peer only. New keys are ECDSA, the
existing RSA CA keeps signing, and a new node enrols with a one-time token. The command line keeps
the PHP node's certificate commands.

## Acceptance criteria

- [ ] Given a mesh of two PHP nodes, when the Rust node connects out and is connected to, then
      remote procedure calls succeed in both directions.
- [ ] Given three nodes in a line, when the first calls the third, then the call is routed over two
      hops.
- [ ] Given a certificate without a role, when its holder calls an administrative method, then the
      call is refused.
- [ ] Given a certificate of a foreign CA or with a wrong UUID, when it connects, then the
      connection is refused.
- [ ] Given the transition mode off, when a PHP certificate without UUID connects, then the
      connection is refused.

## Read first

- Touches: `crates/imedge-adapter-mesh/`, `crates/imedge-adapter-pki/`, `crates/imedge-app/`,
  `crates/imedge-node/`
- [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md).
- Glossary: **Peer link**, **Node certificate**, **Certificate role**, **Enrollment**, **Mixed
  operation**.
- The protocol description of the protocol ticket.

## Blocked by

- docs/plan/rust-migration/04-protocol-and-schema.md
- docs/plan/rust-migration/05-workspace-and-gates.md

## Mode

with the human: it touches peer links, certificates, credentials, or tenant isolation, which
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md) keeps with the human.
