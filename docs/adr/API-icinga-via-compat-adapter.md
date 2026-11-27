# API-icinga-via-compat-adapter: Icinga Web 2 is served by a compat RPC adapter

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the compat RPC adapter and the local socket /run/imedge/node.sock

## Context

Icinga Web 2 calls 31 methods over the local socket, found by a code search, and reads stream
positions in the format of Redis streams. G-5 asks that it keeps working unchanged. G-7 asks for an
interface without Icinga terms.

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
[DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md) serves.

## Latitude

None.

## Alternatives considered

- **Keep the JSON-RPC as the main interface** — ties every client to PHP-era terms.
- **Change Icinga Web 2 first** — the migration then depends on another repository's release.

## Sources / Prior art

- [Target architecture, section 11](../reference/de/zielarchitektur.md)

## Consequences

- Positive: Icinga Web 2 works unchanged during the migration.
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
