# Ticket: Keep inventory records and the change stream in redb

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

The PHP hub reads a Rust node's change stream as it reads a PHP node's, through
`node.streamDbChanges` with positions in the form of Redis stream IDs, and writes it into its
database. The PHP-hub adapter serves that method. The scheduler and the target
health are ported with the PHP behaviour, including the events for interfaces going up or down and
for reboots. The state store keeps inventory records of the domain and writes each change with its
stream entry in one transaction; the PHP-hub adapter of the scenario ticket translates the stream
into the rows and checksums of the PHP hub, as
[ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md) decides. The management
port reads changes forwards and backwards; the compat adapter shows positions in the format of
today. A node started from an imported configuration begins its stream above the last position the
hub stored.

Where the PHP node sends null for a NOT NULL column, such as `sensor_precision`, the PHP-hub
adapter sends the column's default instead (0 for a number), so that the hub's database never
refuses an entry and stops the stream. This is a deliberate deviation from the PHP node, decided by
the maintainer on 2026-11-22; the adapter's golden files mark it.

The cases of `node.getDbStream` and `node.streamDbChanges` keep the PHP node's positive error
code 32603: the node sends it as long as PHP code reads its answers, by the maintainer's decision
of 2026-11-24 (`docs/backlog/php-error-codes-on-the-wire.md`). Another upstream defect that a case
records is fixed, and the case marks it with `deviation`, which says why and holds the PHP node's
response.

When no entry follows the position, the PHP-hub adapter answers `node.streamDbChanges` with null,
never with an empty array. A PHP node without Redis answers an empty array, and the PHP hub then
polls again at once in a tight loop (`schema/php-hub/mesh-protocol.md`, *The change stream
answer*); found by the mesh protocol ticket.

The peer links serve the compat RPC's `node.*` methods of `OVER_LINKS` to the hub's role
(`serve_compat` in `crates/imedge-node/src/peer_links.rs`, the ticket for Icinga Web 2 at the PHP
hub). The PHP-hub adapter's `Methods` hold one `Namespace` per namespace, and `Mesh::offer`
replaces an earlier one and returns it. `serve_compat` replaces the adapter's own `node` on
purpose and stops the start on any other namespace taken. So the adapter's `node.streamDbChanges`
would be dropped silently under `node`: the adapter dispatches by method within a namespace
first, or the composition root joins the two. `node.getDbStream` reaches the hub link once the
compat RPC answers it and `OVER_LINKS` names it.

## Acceptance criteria

- [ ] Given the same scenario results, when they are applied and read through the PHP-hub adapter,
      then the stream entries equal those of the PHP node in table, action, key, checksum, key
      properties, and value.
- [ ] Given the compatibility suite, when the cases of `streamDbChanges` and `getDbStream` run, then
      they pass.
- [ ] Given a PHP hub with MariaDB in the Dev Container, when it reads the stream of a Rust node and
      of a PHP node fed the same scenario results, then its database holds the same rows for
      both.
- [ ] Given a process killed during a write, when the node restarts, then no acknowledged change is
      missing.
- [ ] Given the scheduler and the PHP scheduler with the same targets, when their slots are
      compared, then the distribution is equal.

## Read first

- Touches: `crates/imedge-adapter-store/`, `crates/imedge-domain/`, `crates/imedge-app/`,
  `crates/imedge-adapter-compat/`, `crates/imedge-adapter-php-hub/`
- [DAT-embedded-store-replaces-redis](../../adr/DAT-embedded-store-replaces-redis.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md).
- Glossary: **State store**, **Change stream**, **Stream position**.

## Blocked by

- docs/plan/rust-migration/10-snmp-scenarios.md
- docs/plan/rust-migration/07-compat-node-methods.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the stream format against the PHP code.
