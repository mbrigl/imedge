# DAT-metrics-stay-local: Measurements stay on the node that collects them

- **Status:** ⚪ superseded by [DAT-metrics-stay-local-sensor-excepted](DAT-metrics-stay-local-sensor-excepted.md)
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** the measurement path from collectors to the metric store

## Context

IMEdge exists to store very many measurements in a short time (Q-1). The PHP node stores them on
the node that polls, which spreads the write load. Its path passes JSON, Lua in Redis, a stream,
and a second process before rrdcached ([analysis](../reference/de/analyse.md)).

## Decision

We will store measurements in the metric store of the node that collects them, on the shortest path
to rrdcached.

1. A collector hands measurements to the metric store through a bounded in-memory channel.
2. The metric store writes them to rrdcached in batches.
3. No measurement passes a persistent store before rrdcached.
4. Measurements never travel to the hub.
5. Queries of measurements reach the storing node through the mesh.
6. On overload, the channel drops measurements and counts them.

**Out of scope:** the measurements of Icinga, which the hub stores in a metric store of its own.

## Latitude

None.

## Alternatives considered

- **Central metric store on the hub** — concentrates write load and sends every measurement over the
  network.
- **Buffer measurements in redb** — adds disk writes to the hot path.

## Sources / Prior art

- [Target architecture, section 8](../reference/de/zielarchitektur.md)

## Consequences

- Positive: write load grows with the number of nodes.
- Negative / trade-offs: a node down means its measurements are unreachable until it returns.
- Follow-ups: none.

## Enforcement

The benchmark of Q-1 measures stored measurements per second per node. A test asserts that no
measurement reaches a peer link.
