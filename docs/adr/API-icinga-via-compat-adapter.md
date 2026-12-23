# API-icinga-via-compat-adapter: Icinga Web 2 is served by a compat RPC adapter

- **Status:** 🟢 accepted
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** the compat RPC adapter and the local socket /run/imedge/node.sock

## Context

Icinga Web 2 calls the methods of the PHP node over the local socket `/run/imedge/node.sock`.
`crates/imedge-contract-tests/cases/methods.json` lists them with their call sites. The module
also reads stream positions in the format of Redis streams. G-5 asks that every call of the
recorded compatibility contract returns what the PHP node returns, except a deviation the contract
records with its reason. Q-5 holds that suite in every release against the edge node until the
hub has switched, and against the hub's local socket in MySQL mode. G-7 asks for a management
interface without Icinga terms.

The constraints keep the local socket at `/run/imedge/node.sock`. The edge node serves it, and the
hub in MySQL mode serves it on a hub host
([API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md)).

## Decision

We will serve Icinga Web 2 through a compat RPC adapter on the management port.

1. The compat RPC adapter offers the methods of the compatibility contract on
   `/run/imedge/node.sock`.
2. The compat RPC adapter is the only part of the code that knows Icinga Web 2.
   - The Redis form of a stream position is `StreamId` of `imedge-domain`. The compat RPC adapter
     shares it with the PHP-hub adapter, which serves `node.streamDbChanges`
     ([API-mixed-operation-compatible §4](API-mixed-operation-compatible.md)).
   - The JSON-RPC codes and the text of an invalid position live in `imedge-wire`, which the
     local socket and the peer link share.
3. The compat RPC adapter calls only the management port.
4. `node.enableFeature` is not offered and returns a defined error.
5. `node.wait` exists only in debug builds.

**Out of scope:** the database access of Icinga Web 2, which
[DAT-mysql-mode-ends-with-rest](DAT-mysql-mode-ends-with-rest.md) serves.

## Latitude

None.

## Alternatives considered

- **Keep the JSON-RPC as the main interface** — ties every client to PHP-era terms.
- **Change Icinga Web 2 first** — the migration then depends on another repository's release.

## Sources / Prior art

- [Target architecture, section 11](../reference/de/zielarchitektur.md)
- The recorded compatibility contract under `crates/imedge-contract-tests/cases/`

## Consequences

- Positive: Icinga Web 2 works unchanged while installations move to the Rust node and hub.
- Negative / trade-offs: the adapter carries legacy formats as long as Icinga Web 2 uses them.

## Enforcement

These tests run in CI and cite this ADR with `Verifies:`:

- the tests of the compatibility contract suite, which replay the recorded responses on a socket
  of their own;
- the tests of the compat RPC adapter, which run the contract cases of `node.*` and `snmp.*`
  against the adapter with ports of tests.

The run of the suite against a running Rust node is an ignored test, since CI starts no node. A
session runs it by hand in the Dev Container, through `rust-node.py`, when it changes the compat
RPC adapter or the contract cases.

The tests that cite this ADR stand in these files:

- `crates/imedge-contract-tests/tests/suite.rs` and `crates/imedge-contract-tests/rust-hub.py`;
- `crates/imedge-adapter-compat/tests/socket.rs`, `tests/snmp.rs`, and `tests/hub.rs`, and the
  unit tests of `src/snmp.rs` and `src/stream.rs` of that crate;
- `crates/imedge-adapter-rrd/tests/store.rs` and the unit tests of
  `crates/imedge-adapter-rrd/src/store.rs`;
- the unit tests of `crates/imedge-app/src/discovery.rs`;
- `crates/imedge-hub/tests/local_socket.rs`;
- `crates/imedge-node/tests/compat_over_links.rs` and `crates/imedge-node/tests/peer_links.rs`;
- `scripts/check-build.sh`, which finds no `node.wait` in a release binary (clause 5).
