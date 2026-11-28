# ARC-roles-by-composition: Edge and hub are compositions in crates and programs of their own

- **Status:** 🟡 proposed
- **Date:** 2026-11-28
- **Deciders:** Project maintainer
- **Applies to:** crates/imedge-node, the composition crate of the hub, and the node configuration

## Context

The analysis found edge and central duties mixed in the PHP node: an edge node with the inventory
feature holds central database credentials ([reference](../reference/de/analyse.md)). Today's
installations often run everything on one node.

The first draft of 2026-11-18 built all roles from one composition root, `imedge-node`, and chose
them by Cargo features. On 2026-11-28 the maintainer asked that hub and edge be separated by crate
and, where possible, built as programs of their own. The separation by crate makes the boundary
one that the dependency graph holds: a crate that does not depend on the adapters of the other
role cannot wire them, whatever its features say. All-in-one installations then run both programs
on one host, each as a service of its own, connected through the mesh.

## Decision

We will build the edge and the hub as compositions of adapters in crates and programs of their
own, on shared crates.

1. The edge role wires collectors, the local metric store, the state store, peer links, and the
   local socket.
2. The hub role wires the inventory repository, configuration distribution, Icinga ingest, the CA,
   REST, and the compat RPC.
3. An all-in-one installation runs the program of the edge and the program of the hub on one host,
   each as a service of its own, connected through the mesh as any edge node and hub are.
4. An edge node holds no database credentials and no credentials of targets assigned to another
   node.
5. Each role has a composition crate of its own that builds a program of its own: the edge
   `imedge-node` with the program `imedge`, the hub a crate of its own with the program
   `imedge-hub`. The domain, the application crate, the wire format, and the adapters both roles
   use are shared crates. Neither composition crate depends on the other, nor on an adapter only
   the other role wires.
6. Until the hub's crate exists, the Cargo features `edge`, `hub`, and `all-in-one` of
   `imedge-node` mark the roles, and the configuration names one of them. The hub's crate replaces
   the feature `hub`; then the edge's program refuses a configuration of the role hub.

**Out of scope:** high availability of the hub; the support of the PHP hub, which the Cargo
feature `php-hub` of `imedge-node` already lets a build leave out, and whether to split its adapter
(`docs/backlog/php-hub-adapter-split-undecided.md`).

## Latitude

The name of the hub's crate, and whether the shared parts of the mesh move into a crate of their
own when the hub's crate is made.

## Alternatives considered

- **One composition root, roles chosen by Cargo features** — the first draft of this ADR. One
  program and one package, but the boundary between the roles is only as strong as every `cfg`
  gate, and a mistake in a feature list builds hub adapters into an edge binary unnoticed.
- **A third program for all-in-one, both compositions in one process** — saves a service on small
  installations, but builds, tests, and packages a third combination, and brings back into one
  process the duties the analysis wants apart.
- **One role with every feature on** — keeps the credential problem the analysis found.

## Sources / Prior art

- [Target architecture, section 6](../reference/de/zielarchitektur.md)

## Consequences

- Positive: a lean edge program that cannot carry hub adapters; credentials stay central; the
  dependency graph shows the boundary, so a check can decide it.
- Negative / trade-offs: two programs to package, start, and update; an all-in-one host runs two
  services and a mesh link between them; the mesh and the PKI are wired in two composition crates.
- Follow-ups: whether the hub needs high availability; the hub's tickets of the plan, which name
  `crates/imedge-node/`, are pointed at the hub's crate when it is made; the role key of the
  configuration, and the import of a PHP node of the role all-in-one, which then yields two
  configurations; the packaging of the hub's program.

## Enforcement

A test builds each role and asserts which adapters the composition root wires. A test of the
configuration distribution asserts that an edge node receives only its own targets. Once the hub's
crate exists, a check of the dependency graph (`cargo tree`) asserts that neither composition crate
depends on the other or on an adapter only the other role wires, and `scripts/check-build.sh`
builds both programs statically.
