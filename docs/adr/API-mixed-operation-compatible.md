# API-mixed-operation-compatible: Rust edge nodes speak the protocol of the PHP hub

- **Status:** 🟢 accepted
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** the mesh protocol, the calls a PHP hub makes to a node, change stream entries and positions, and RRD files

## Context

The migration runs in two steps. In step 1 only the edge nodes become Rust. The PHP hub and its
MySQL database stay unchanged. The Icinga Web 2 module also stays unchanged: it reads and writes
that database and reaches the nodes through its local node and the mesh. In step 2 the hub becomes
Rust; it serves Rust nodes only. Edge nodes switch one at a time, so PHP and Rust edge nodes share
one mesh and one PHP hub until the last edge node has switched.

G-3, G-6, and G-11 compare with the PHP behaviour. G-1 holds a scenario to its golden file, which
is the PHP node's output for a scenario the PHP node runs; for those scenarios it compares with
the PHP node too.

The PHP hub (`inventory-feature` at the commit of
[`reference/README.md`](../reference/README.md), `ConnectionSubscriber.php`,
`SnmpFeatureLoader.php`) talks to every node that connects to it in this order:

1. `node.getName`; a name that contains `/` is taken for a sub-process and skipped;
2. `node.getAvailableMethods`; the hub then registers the node in its table `datanode`;
3. `snmp.setCredentials` with the credentials of the node's targets and discovery candidates, as
   plain text rows of the database, if the node offers the method;
4. `snmp.setKnownTargets` with UUID, address, port, credential UUID, and state of each target;
5. `node.streamDbChanges` every 2 seconds, from a position in the form of a Redis stream ID such as
   `0-0`, which the hub keeps in its own Redis, if the node offers the method.

## Decision

We will make Rust edge nodes speak the protocol of the PHP hub, so that a PHP hub serves them as it
serves PHP nodes.

1. Peer links speak netstring-framed JSON-RPC as the PHP nodes do.
2. A Rust edge node answers `node.getName` and `node.getAvailableMethods` as a PHP edge node does,
   with a name without `/`.
3. A Rust edge node accepts `snmp.setCredentials` and `snmp.setKnownTargets` in the form the PHP
   hub sends them, and polls the targets it receives.
4. A Rust edge node answers `node.streamDbChanges` with positions in the form of Redis stream IDs,
   without running Redis.
5. Change stream entries carry table, action, key, checksum, key properties, and value as today,
   with the tables and columns of the PHP hub's schema.
6. A Rust node that replaces a PHP node starts its change stream above the last position the hub
   stored for it.
7. The calls of items 2 to 4 are allowed to a peer whose certificate the transition mode of
   [SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md) accepts.
8. RRD files keep their format and their paths.
9. These rules hold in step 1. Step 2 may replace the protocol between hub and nodes, since its
   hub serves Rust nodes only.

**Out of scope:** the protocol between a Rust hub and Rust nodes in step 2, and the central
database of the Rust hub, which
[DAT-central-store-own-schema](DAT-central-store-own-schema.md) and
[DAT-mysql-mode-ends-with-rest](DAT-mysql-mode-ends-with-rest.md) decide.

## Latitude

None.

## Alternatives considered

- **A new protocol for Rust nodes** — the PHP hub would have to change, and step 1 promises an
  unchanged hub.
- **Switch the hub first** — the hub and its store change before the first Rust node runs.
- **Keep the PHP protocol in step 2 as well** — the Rust hub serves Rust nodes only, so that step
  2 may carry encrypted credentials and per-node data.

## Sources / Prior art

- [Target architecture, section 11](../reference/de/zielarchitektur.md)
- `inventory-feature` at the analysed commit: `src/ConnectionSubscriber.php`,
  `src/SnmpFeatureLoader.php`, `src/InventoryRunner.php`

## Consequences

- Positive: the first Rust nodes run without a change to the hub, the database, or Icinga Web 2.
- Positive: a node switches back to PHP without touching the hub.
- Negative / trade-offs: in step 1 a Rust edge node receives credentials in plain text over mTLS,
  as PHP nodes do; it still stores them protected (Q-4).
- Negative / trade-offs: the protocol, the change stream format, and the PHP hub's quirks are
  frozen until the hub switches.
- Follow-ups: none; the protocol between the Rust hub and Rust nodes has a record of its own
  ([API-hub-link-protocol](API-hub-link-protocol.md)).

## Enforcement

Integration tests against a PHP hub in the Dev Container cite this ADR with `Verifies:`. They
cover:

- a Rust edge node that the PHP hub registers, hands credentials and targets to, and polls the
  change stream of;
- change stream entries of a Rust edge node that the PHP hub writes into its database as it does
  for a PHP edge node;
- mesh calls in both directions with PHP nodes;
- identical RRD values.

The tests that cite this ADR stand in these files:

- `crates/imedge-adapter-php-hub/tests/links.rs`, `tests/mesh.rs`, and `tests/php_node.rs`, and
  the unit tests of `src/stream.rs` and `src/targets.rs` of that crate;
- `crates/imedge-adapter-compat/tests/snmp.rs` and `crates/imedge-adapter-compat/tests/socket.rs`;
- `crates/imedge-adapter-icinga/tests/php_parity.rs`, `crates/imedge-adapter-icinga/tests/spool.rs`,
  and the unit tests of `src/api.rs` and `src/perfdata.rs` of that crate;
- `crates/imedge-adapter-rrd/tests/php_parity.rs`, `crates/imedge-adapter-rrd/tests/store.rs`, and
  the unit tests of `src/layout.rs` and `src/store.rs` of that crate;
- the unit tests of `crates/imedge-app/src/targets.rs`;
- `crates/imedge-contract-tests/tests/suite.rs`, `crates/imedge-contract-tests/hub-rows.py`, and
  `crates/imedge-contract-tests/switch-edge.py`;
- `crates/imedge-domain/tests/definitions.rs`;
- `crates/imedge-hub/tests/icinga.rs` and `crates/imedge-hub/tests/import.rs`;
- `crates/imedge-node/tests/compat_over_links.rs`, `tests/golden_stream.rs`,
  `tests/migrate_php.rs`, `tests/php_hub_peer_link.rs`, `tests/rrd_adopted.rs`, and
  `tests/rrd_files.rs` of that crate;
- `crates/imedge-php-schema/tests/rrd_files.rs`.
