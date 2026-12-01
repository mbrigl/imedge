# DAT-metrics-local-sensor-value-travels: Measurements stay on the node, but a sensor's current value travels with its inventory record to either hub

- **Status:** 🟡 proposed
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the measurement path from collectors to the metric store, and what a node sends over a peer link or the hub link
- **Supersedes:** [DAT-metrics-stay-local-sensor-excepted](DAT-metrics-stay-local-sensor-excepted.md)

## Context

[DAT-metrics-stay-local-sensor-excepted](DAT-metrics-stay-local-sensor-excepted.md) stores
measurements on the node that collects them. Its clause 4 keeps measurements off the hub. Its
clause 7 allows one exception: while a node serves the PHP hub, the column `sensor_value` of the
PHP hub's table `inventory_physical_entity_sensor` may carry the measured value of a sensor. IMEdge
stores very many measurements in a short time (Q-1), and storing them on the polling node spreads
the write load.

The scenario `entity-sensors` both measures and records the value of a sensor
(`entPhySensorValue`). The domain's inventory record `entity_sensor` carries it as its field
`value`; `crates/imedge-adapter-php-hub/src/translation.toml` maps that field onto the column
`sensor_value`.

Step 2 brings the Rust hub and its hub link
([API-hub-node-protocol](API-hub-node-protocol.md)). API-hub-node-protocol §7 makes a change
stream entry carry the fields of an inventory record in the words of the domain. The hub plan's
ticket of the change streams sends those fields over the hub link. So the sensor's `value` reaches
the Rust hub, and the earlier clause 7 names only the PHP hub's column. Without a decision, the
Rust hub would either break clause 4 or receive a sensor record without the value the PHP hub
shows.

The earlier clause 5 lets queries of measurements reach the storing node through the mesh. The
Rust hub reaches an edge node over the hub link, not through the mesh
([API-hub-node-protocol §1](API-hub-node-protocol.md) and
[API-hub-node-protocol §9](API-hub-node-protocol.md)). Its REST reads of measurements thus need
clause 5 widened to the hub link.

The maintainer decided on 2026-11-30: the current value of a sensor may travel as an attribute of
the inventory record over the hub link to the Rust hub too, and no other measurement may.

## Decision

We will store measurements on the collecting node, on the shortest path to rrdcached. We will
keep them off every link to a hub, but for a sensor's current value and the answers to a query.

1. A collector must hand measurements to the metric store through a bounded in-memory channel.
2. The metric store must write them to rrdcached in batches.
3. No measurement may pass a persistent store before rrdcached.
4. A node must never send a measurement to a hub unasked, except as clause 7 allows.
   - What a node sends unasked is a change stream entry or another message the node starts.
5. Queries of measurements must reach the storing node, over the mesh or over the hub link.
   - The node's answer to such a query may carry measured values to the asking hub.
6. On overload, the channel must drop measurements and count them.
7. The field `value` of the inventory record `entity_sensor` may carry the current measured value
   of the sensor.
   - While a node serves the PHP hub, that value may travel over the peer link in the column
     `sensor_value` of the table `inventory_physical_entity_sensor`.
   - That value may travel over the hub link as the field `value` of a change stream entry.
   - No other measured value may reach a peer link or the hub link in what a node sends unasked.

**Out of scope:**

- the measurements of Icinga, which the hub stores in a metric store of its own;
- where measurements may leave the hub, such as the export that
  [DAT-icinga-measurements-optionally-to-clickhouse](DAT-icinga-measurements-optionally-to-clickhouse.md)
  decides.

## Latitude

None.

## Alternatives considered

- **Keep DAT-metrics-stay-local-sensor-excepted unchanged** — the hub link then carries a
  measured value that clause 7 does not allow. Or the Rust hub drops the field, and its sensor
  view differs from the PHP hub's, against G-4.
- **Leave the field `value` out of the record over the hub link** — the Rust hub holds sensors
  without a value. The import from the PHP hub's database brings the values, and the next change
  stream entry would not keep them, so G-4 compares unequal.
- **Exempt any field that a scenario both records and measures** — wider than the one case. It
  lets a new such field reach a hub without a decision, which the earlier ADR already refused.
- **Send the sensor's value as a measurement into a metric store of the hub** — a time series on
  the hub, against clause 4, for a value the record already holds.

## Sources / Prior art

- [Target architecture, section 8](../reference/de/zielarchitektur.md)
- The table `inventory_physical_entity_sensor` of the PHP hub, as
  `crates/imedge-adapter-php-hub/src/translation.toml` maps the record `entity_sensor` onto it.
- [API-hub-node-protocol §7](API-hub-node-protocol.md), on the fields of a change stream entry.
- The hub plan, `docs/plan/hub/spec.md`, *ADR impact*, decision 7.

## Consequences

- Positive: write load grows with the number of nodes. Both hubs show the current value of each
  sensor, so G-4 compares equal.
- Positive: a test of the same kind guards each link against a further measured value.
- Negative / trade-offs: a node down means its measurements are unreachable until it returns. A
  hub holds a sensor's value as of the last inventory change, which is not a time series.
- Follow-ups: whether the exception over the peer link ends once no PHP hub is left in the mesh.

## Enforcement

The benchmark of Q-1 measures stored measurements per second per node.

The test `no_measurement_reaches_a_peer_link` in `crates/imedge-node/tests/metrics_stay_local.rs`
cites this ADR with `Verifies:`. It fails when a measured value reaches a peer link unasked, outside
the column of clause 7. It also fails when a further measured value of a scenario reaches an
inventory record without a decision. `a_measurement_sent_over_the_link_is_found` shows that the
check finds a measured value on the link.

The hub plan's ticket of the change streams adds a test of the same kind for the hub link, citing
this ADR with `Verifies:`. It fails when a message the node starts carries a measured value
over the hub link outside the field `value` of the record `entity_sensor`.
The answers to a query of clause 5 are excepted. It also shows that its check finds a measured value
on the hub link.
