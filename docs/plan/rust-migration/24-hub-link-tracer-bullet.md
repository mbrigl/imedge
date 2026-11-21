# Ticket: Connect a Rust node to the PHP hub and exchange one call

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

A developer sees early whether a Rust node gets through to the unchanged PHP hub at all. The
riskiest part of the link, the TLS of the PHP hub's RSA CA, is settled before the rest of the
compatibility work: this ticket is the tracer bullet the maintainer asked for on 2026-11-21, and it
runs right after the scenario ticket.

A Rust node receives its certificate from the PHP hub's CA through the PHP node's certificate
commands. It opens the peer link to a PHP hub with MariaDB in the Dev Container, using the codec of
the mesh protocol ticket, and exchanges one remote procedure call in each direction. The link, the
codec use, and the trust in the PHP CA live in `crates/imedge-adapter-php-hub/`, as
[ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md) decides. What holds no PHP
specifics, such as loading the node's key and certificate, goes to `crates/imedge-adapter-pki/`.
Roles, routing over several hops, refusal of foreign certificates, and the full transition mode stay
with the mesh and PKI ticket.

## Acceptance criteria

- [ ] Given a Rust node whose certificate the PHP CA signed through the certificate commands, when
      it connects to a PHP hub, then the link is accepted.
- [ ] Given that link, when the Rust node calls a method of the hub and the hub calls a method of
      the Rust node, then both calls return their answer.
- [ ] Given the commits of the branch, when they are listed, then changes to the PHP-hub adapter and
      generic changes stand in separate commits.

## Read first

- Touches: `crates/imedge-adapter-php-hub/`, `crates/imedge-adapter-pki/`, `crates/imedge-node/`
- [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md).
- Glossary: **Peer link**, **Node certificate**.
- The protocol description and the codec of the mesh protocol ticket.

## Blocked by

- docs/plan/rust-migration/23-mesh-protocol.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md). Stop
before a file of the PHP repositories is copied while the licence is unsettled.
