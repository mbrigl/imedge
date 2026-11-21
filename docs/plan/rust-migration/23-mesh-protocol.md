# Ticket: Describe the mesh protocol of the PHP nodes and record the hub's calls

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

A developer without PHP knowledge can implement a peer that talks to PHP nodes. The session derives
from the PHP repositories at the analysed commits the netstring framing, the JSON-RPC forms, the
routing messages, the connection set-up, the peer types, and the fields of change stream entries.
Recorded messages become test data. The session puts the codec of the wire format into
`crates/imedge-adapter-php-hub/`, as
[ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md) decides. The compatibility
suite of the socket contract ticket also records the calls a PHP hub makes to a node over a peer
link: `node.getName`, `node.getAvailableMethods`, `snmp.setCredentials`, `snmp.setKnownTargets`, and
`node.streamDbChanges`, taken at a PHP hub with MariaDB in the Dev Container. What has to last moves
into the architecture overview and the glossary.

This ticket serves only the compatibility with the PHP hub. It was split from the protocol and
schema ticket and the socket contract ticket. It runs right after the scenario ticket and before
the metric store, so that the tracer bullet to the PHP hub settles the riskiest part early, by the
maintainer's decisions of 2026-11-21.

## Acceptance criteria

- [ ] Given the description, when a test client built from it alone connects to a PHP node, then it
      exchanges a remote procedure call (checked again in the mesh ticket).
- [ ] Given a PHP hub that a PHP edge node connects to, when the suite is read, then it holds the
      hub's calls to the node in their order, with the forms of credentials and targets the hub
      sends.

## Read first

- Touches: `crates/imedge-adapter-php-hub/`, `crates/imedge-contract-tests/`,
  `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md).
- Glossary: **Peer link**, **Change stream**, **Stream position**.
- [`reference/README.md`](../../reference/README.md): the analysed commits.

## Blocked by

- docs/plan/rust-migration/10-snmp-scenarios.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md). Stop
before a file of the PHP repositories is copied while the licence is unsettled; describing the
protocol in own words is allowed and carries the marker of `docs/CONVENTIONS.md`.
