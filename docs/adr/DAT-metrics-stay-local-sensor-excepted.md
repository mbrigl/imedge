# DAT-metrics-stay-local-sensor-excepted: Measurements stay on the node, but the sensor row of the PHP hub

- **Status:** ⚪ superseded by [DAT-metrics-local-sensor-value-travels](DAT-metrics-local-sensor-value-travels.md)
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** the measurement path from collectors to the metric store, and what a node sends over a peer link
- **Supersedes:** [DAT-metrics-stay-local](DAT-metrics-stay-local.md)

## Context

[DAT-metrics-stay-local](DAT-metrics-stay-local.md) stores measurements on the node that collects
them, and says that measurements never travel to the hub. IMEdge exists to store very many
measurements in a short time (Q-1), and storing them on the polling node spreads the write load.

The scenario `entity-sensors` both measures and records the value of a sensor
(`entPhySensorValue`). In mixed operation, the PHP hub reads the record from the change stream into
its table `inventory_physical_entity_sensor`. Its schema has the column `sensor_value` for the value
([API-mixed-operation-compatible](API-mixed-operation-compatible.md)). That row carries a measured
value over the peer link, which the earlier ADR forbids without exception. The test of its
*Enforcement* turned this up. The maintainer decided on 2026-11-27 to allow this one column, and
nothing else.

## Decision

We will store measurements on the collecting node, on the shortest path to rrdcached, and keep them
off the peer links but for one column.

1. A collector hands measurements to the metric store through a bounded in-memory channel.
2. The metric store writes them to rrdcached in batches.
3. No measurement passes a persistent store before rrdcached.
4. Measurements never travel to the hub, except as clause 7 allows.
5. Queries of measurements reach the storing node through the mesh.
6. On overload, the channel drops measurements and counts them.
7. While a node serves the PHP hub, the column `sensor_value` of a change stream entry of the
   table `inventory_physical_entity_sensor` may carry the measured value of the sensor. No other
   measured value may reach a peer link.

**Out of scope:** the measurements of Icinga, which the hub stores in a metric store of its own.
Also out of scope: the answers to a query of clause 5.

## Latitude

None.

## Alternatives considered

- **Central metric store on the hub** — concentrates write load and sends every measurement over the
  network.
- **Buffer measurements in redb** — adds disk writes to the hot path.
- **Leave `sensor_value` empty in the sensor row** — breaks the PHP hub's view of its sensors in
  mixed operation, which
  [API-mixed-operation-compatible](API-mixed-operation-compatible.md) rules out.
- **Exempt any field that a scenario both records and measures** — wider than the one case the PHP
  hub's schema requires, and it lets a new such field reach the hub without a decision.

## Sources / Prior art

- [Target architecture, section 8](../reference/de/zielarchitektur.md)
- The table `inventory_physical_entity_sensor` of the PHP hub, as
  `crates/imedge-adapter-php-hub/src/translation.toml` maps the record `entity_sensor` onto it.

## Consequences

- Positive: write load grows with the number of nodes. The PHP hub keeps showing the value of each
  sensor in mixed operation.
- Negative / trade-offs: a node down means its measurements are unreachable until it returns. The
  hub holds a sensor's value as of the last inventory change, which is not a time series.
- Follow-ups: whether the exception stays once no PHP hub is left in the mesh.

## Enforcement

The benchmark of Q-1 measures stored measurements per second per node.

The test `no_measurement_reaches_a_peer_link` in `crates/imedge-node/tests/metrics_stay_local.rs`
fails when a measured value reaches a peer link outside the column of clause 7. It also fails when
a further measured value of a scenario reaches an inventory record without a decision.
`a_measurement_sent_over_the_link_is_found` shows that the check finds a measured value on the link.
