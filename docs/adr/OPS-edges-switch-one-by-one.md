# OPS-edges-switch-one-by-one: Edge nodes switch one at a time against the PHP hub

- **Status:** 🟢 accepted
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** the migration command of an edge node, the rollout runbook, the rollback script, and the mixed operation of step 1

## Context

An installation moves from PHP to Rust in two steps
([Strategy](../SPECIFICATION.md#strategy)). In step 1 only the edge nodes become Rust, and they
talk to the unchanged PHP hub
([API-mixed-operation-compatible](API-mixed-operation-compatible.md)). The central database, the
hub, and the Icinga Web 2 module do not change while an edge node switches. Nothing then forces
the nodes of a location to switch together. A switch of a whole site at once is needed only where
the hub moves to a new database first, and in step 1 it does not.

A switched node meets the rows that the PHP node wrote to the hub. The hub writes a node's rows
from its change stream alone. A row the Rust node never creates or deletes would stay at the hub
as the PHP node left it. A row deleted too early would be lost while the device still holds it.

## Decision

We will switch edge nodes from PHP to Rust one at a time, each with its own rollback, while the
PHP hub keeps running.

1. A node switches only after the shadow operation of a Rust edge node against the PHP hub has
   passed.
2. The migration command switches one edge node. It imports the node's configuration and
   certificate, and it reuses the node's RRD files. It takes over the rows the PHP node wrote to
   the hub. It starts the node's change stream above the last position the hub stored for it.
   - The node holds each row it took over as an unconfirmed record. Its first poll that yields
     the record compares with it, so a changed row reaches the hub as an update.
   - The node must delete a row it took over only after every scenario planned for the row's
     target got its whole answer from that target. A target that does not answer deletes nothing.
     A scenario that gets part of its answer deletes nothing.
   - Every collector must report for each target whether it answered the whole request. A
     collector must not report a timeout, an error, or a walk cut short as an answer.
3. The rollback script restores the PHP node of that one host with its data. The rows the Rust
   node updated or deleted at the hub stay as the Rust node left them. The PHP node writes such a
   row again only when its own value of the row changes.
4. The PHP hub, its database, and the Icinga Web 2 module stay untouched by a switch or a
   rollback. The hub writes the rows of a node from the node's change stream only, as it does for
   a PHP node.
5. The mixed operation of step 1 ends when the last edge node has switched.

**Out of scope:** the order of the nodes and the dates of their switches; the switch of the hub in
step 2.

## Latitude

None.

## Alternatives considered

- **Start the stream above the hub's position and take over no row** — the hub then skips the
  Rust node's create of every row it holds. It keeps the PHP node's values until they change, and
  it keeps for good every row the Rust node never yields.
- **Delete the rows a scenario did not yield after that scenario's first poll** — simpler, but
  a target whose other scenarios have not answered yet, or a context of a scenario that timed out,
  would lose rows the device still holds.
- **Each site at once** — needed only while the hub switches first; larger steps and larger
  rollbacks without a reason in step 1.
- **All nodes at once** — no fallback once a defect shows up in production.

## Sources / Prior art

- [Target architecture, section 12](../reference/de/zielarchitektur.md)

## Consequences

- Positive: each switch is small, and a rollback touches one host.
- Positive: a pilot node runs in production long before the hub changes.
- Negative / trade-offs: PHP and Rust edge nodes share the mesh and the hub for the whole of
  step 1, so the PHP protocol stays frozen that long.
- Negative / trade-offs: a target whose scenario never gets its whole answer keeps the PHP node's
  rows that no scenario yields. A row the PHP node changes after the hub caught up and before it
  stops stays as the hub had it until it changes again.
- Negative / trade-offs: after a rollback, a row the Rust node deleted stays missing at the hub
  while the PHP node's own records still hold it.
- Follow-ups: the switch of the hub in step 2, once every edge node runs Rust.

## Enforcement

A test of the migration command cites this ADR with `Verifies:`:
`crates/imedge-contract-tests/switch-edge.py`. Against a PHP hub in the Dev Container, it switches
one PHP edge node to Rust while a second PHP edge node keeps running, and rolls the first back.

Tests cite this ADR for the rows a migration takes over:

- a switched node brings the hub's rows to the device it polls;
- a silent target keeps its rows;
- a context of a scenario that times out deletes nothing.

The tests that cite this ADR with `Verifies:` stand in these files:

- `crates/imedge-adapter-php-hub/src/hub_db.rs`, `crates/imedge-adapter-php-hub/src/stream.rs`,
  `crates/imedge-adapter-php-hub/tests/compare.rs`, and
  `crates/imedge-adapter-php-hub/tests/php_node.rs`;
- `crates/imedge-adapter-rrd/src/inventory.rs` and `crates/imedge-adapter-rrd/tests/store.rs`;
- `crates/imedge-adapter-store/tests/store.rs`;
- `crates/imedge-app/src/answer.rs`, `crates/imedge-app/src/inventory.rs`,
  `crates/imedge-app/src/metric_files.rs`, `crates/imedge-app/src/snmp_collect.rs`, and
  `crates/imedge-app/src/snmp_targets.rs`;
- `crates/imedge-node/src/composition.rs`, `crates/imedge-node/src/main.rs`,
  `crates/imedge-node/src/migrate_php.rs`, and `crates/imedge-node/src/no_follow.rs`;
- `crates/imedge-node/tests/import_php.rs`, `crates/imedge-node/tests/migrate_php.rs`,
  `crates/imedge-node/tests/packaging.rs`, `crates/imedge-node/tests/rrd_adopted.rs`, and
  `crates/imedge-node/tests/switched_rows.rs`;
- `crates/imedge-contract-tests/switch-edge.py`.

**Not mechanically decidable:** the order of the steps of a switch is a matter of the runbook,
which the human reviews.
