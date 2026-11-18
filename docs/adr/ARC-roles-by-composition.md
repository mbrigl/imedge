# ARC-roles-by-composition: Edge, hub, and all-in-one are compositions of one codebase

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** crates/imedge-node and the node configuration

## Context

The analysis found edge and central duties mixed in the PHP node: an edge node with the inventory
feature holds central database credentials ([reference](../reference/de/analyse.md)). Today's
installations often run
everything on one node.

## Decision

We will build the node roles edge, hub, and all-in-one as compositions of adapters from one
codebase.

1. The edge role wires collectors, the local metric store, the state store, peer links, and the
   local socket.
2. The hub role wires the inventory repository, configuration distribution, Icinga ingest, the CA,
   REST, and the compat RPC.
3. The all-in-one role wires both sets.
4. An edge node holds no database credentials and no credentials of targets assigned to another
   node.
5. Cargo features select the adapters each role builds.

**Out of scope:** high availability of the hub.

## Latitude

None.

## Alternatives considered

- **Separate programs for edge and hub** — duplicates the mesh, PKI, and packaging.
- **One role with every feature on** — keeps the credential problem the analysis found.

## Sources / Prior art

- [Target architecture, section 6](../reference/de/zielarchitektur.md)

## Consequences

- Positive: a lean edge binary; credentials stay central.
- Negative / trade-offs: the build matrix grows by the roles.
- Follow-ups: whether the hub needs high availability.

## Enforcement

A test builds each role and asserts which adapters the composition root wires. A test of the
configuration distribution asserts that an edge node receives only its own targets.
