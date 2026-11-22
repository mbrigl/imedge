# Ticket: Show a Rust node in Icinga Web 2

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

An operator sees a Rust node in Icinga Web 2 like a PHP node: name, connections, listeners,
features, and routes. The management port gets the node use cases; the compat RPC adapter offers the
`node.*` methods of the contract on the local socket and forwards calls to remote nodes through a
port that the PHP-hub adapter serves over its link to the hub. The PHP-hub adapter answers the hub's
`node.getName` and `node.getAvailableMethods` through the same use cases, as
[ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md) decides. The method that
loads features over RPC is answered with a defined error. The command line uses the same socket.

Where the contract suite records an upstream defect of the PHP node as an error case, the Rust
node answers correctly instead, by the maintainer's decision of 2026-11-22. The session re-records
those cases as the correct answer and marks each as a deliberate deviation in the case file, and
Icinga Web 2 keeps working. Examples are `snmp.scenario` failing for the discovery view and the
positive error codes 32602 and 32603.

## Acceptance criteria

- [ ] Given the compatibility suite, when it runs against the Rust node, then every `node.*` case
      passes.
- [ ] Given `node.enableFeature`, when it is called, then a defined error returns and nothing is
      loaded.
- [ ] Given Icinga Web 2 connected to the socket, when the node views are opened, then they show the
      Rust node; screenshots are attached to the pull request.

## Read first

- Touches: `crates/imedge-adapter-compat/`, `crates/imedge-adapter-php-hub/`, `crates/imedge-app/`,
  `crates/imedge-node/`
- [API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md),
  [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md).
- Glossary: **Management port**, **Compat RPC**.

## Blocked by

- docs/plan/rust-migration/03-compat-contract.md
- docs/plan/rust-migration/06-mesh-and-pki.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the calls against the recorded contract.
