# Ticket: Record the compatibility contract of the local socket

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

A developer can run a suite against any socket that tells whether it behaves like the PHP node
for Icinga Web 2. The session completes the list of methods Icinga Web 2 calls, starting from the
31 found by a code search and including names composed at run time. It records request and
response of each method, error cases included, at a running PHP node, and turns them into a
suite in its own crate. Fields that change by nature, such as timestamps and UUIDs, are compared
by structure. Stream positions in the format of Redis streams are part of the contract. The suite
also records the calls a PHP hub makes to a node over a peer link: `node.getName`,
`node.getAvailableMethods`, `snmp.setCredentials`, `snmp.setKnownTargets`, and
`node.streamDbChanges`, taken at a PHP hub with MariaDB in the Dev Container.

## Acceptance criteria

- [ ] Given the suite and a running PHP node, when the suite runs against its socket, then every
      case passes.
- [ ] Given each method of the list, when the suite is read, then it holds at least one success case
      and one error case for it.
- [ ] Given `streamDbChanges`, `getDbStream`, and `streamDiscoveryJobResults`, when their cases run,
      then the positions `+`, `-`, `0-0`, and `<ms>-<n>` are covered.
- [ ] Given a PHP hub that a PHP edge node connects to, when the suite is read, then it holds the
      hub's calls to the node in their order, with the forms of credentials and targets the hub
      sends.

## Read first

- Touches: `crates/imedge-contract-tests/`, `docs/GLOSSARY.md`
- [API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md).
- Glossary: **Compat RPC**, **Compatibility contract**, **Stream position**.
- [`reference/de/zielarchitektur.md`](../../reference/de/zielarchitektur.md), section 11: the 31
  methods.

## Blocked by

- docs/plan/rust-migration/02-baseline.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the recorded contract against the PHP code.
