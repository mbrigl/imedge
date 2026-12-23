# DAT-metrics-local-sensor-value-travels: Measurements stay on the node, but a sensor's current value travels with its inventory record to either hub

- **Status:** 🟢 accepted
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the measurement path from collectors to the metric store, and what a node sends over a peer link or the hub link

## Context

IMEdge exists to store very many measurements in a short time (Q-1). Storing them on the node
that polls spreads the write load. The PHP node does so too, but its path passes JSON, Lua in
Redis, a stream, and a second process before rrdcached ([analysis](../reference/de/analyse.md)).

The scenario `entity-sensors` both measures and records the value of a sensor
(`entPhySensorValue`). The domain's inventory record `entity_sensor` carries it as its field
`value`. `crates/imedge-php-schema/src/translation.toml` maps that field onto the column
`sensor_value` of the PHP hub's table `inventory_physical_entity_sensor`.

A node can reach a hub on two kinds of link:

- **The peer link to the PHP hub.** In mixed operation, the PHP hub reads the record from the
  change stream into its table. It shows the column `sensor_value` in its view of the sensors,
  which [API-mixed-operation-compatible](API-mixed-operation-compatible.md) keeps working.
- **The hub link to the Rust hub.** A change stream entry carries the fields of an inventory
  record in the words of the domain
  ([API-hub-link-protocol §8](API-hub-link-protocol.md)). So the sensor's
  field `value` reaches the Rust hub. G-4 compares the Rust hub's inventory with the PHP hub's,
  and the PHP hub shows the value.

The Rust hub reaches an edge node over the hub link, not through the mesh
([API-hub-link-protocol §1](API-hub-link-protocol.md) and
[API-hub-link-protocol §10](API-hub-link-protocol.md)). Its REST reads of
measurements thus ask the storing node over the hub link.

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

- **No measurement ever travels to a hub, and queries reach the storing node through the mesh
  alone** — the first rule. It did not stand, because the PHP hub's sensor row carries a measured
  value over the peer link, and because the Rust hub reaches an edge node over the hub link and
  not through the mesh.
- **An exception for the PHP hub's column `sensor_value` alone** — the second rule. It did not
  stand once the Rust hub came: the hub link then carries the field `value`, which that exception
  did not allow. Or the Rust hub drops the field, and its sensor view differs from the PHP hub's,
  against G-4.
- **Leave `sensor_value` empty in the PHP hub's sensor row** — breaks the PHP hub's view of its
  sensors in mixed operation, which
  [API-mixed-operation-compatible](API-mixed-operation-compatible.md) rules out.
- **Leave the field `value` out of the record over the hub link** — the Rust hub holds sensors
  without a value. The import from the PHP hub's database brings the values, and the next change
  stream entry would not keep them, so G-4 compares unequal.
- **Exempt any field that a scenario both records and measures** — wider than the one case. It
  lets a new such field reach a hub without a decision.
- **Send the sensor's value as a measurement into a metric store of the hub** — a time series on
  the hub, against clause 4, for a value the record already holds.
- **Central metric store on the hub** — concentrates write load and sends every measurement over
  the network.
- **Buffer measurements in redb** — adds disk writes to the hot path.

## Sources / Prior art

- [Target architecture, section 8](../reference/de/zielarchitektur.md)
- [Analysis](../reference/de/analyse.md), on the measurement path of the PHP node
- The table `inventory_physical_entity_sensor` of the PHP hub, as
  `crates/imedge-php-schema/src/translation.toml` maps the record `entity_sensor` onto it.
- [API-hub-link-protocol §8](API-hub-link-protocol.md), on the fields of a
  change stream entry.

## Consequences

- Positive: write load grows with the number of nodes. Both hubs show the current value of each
  sensor, so G-4 compares equal.
- Positive: a test of the same kind guards each link against a further measured value.
- Negative / trade-offs: a node down means its measurements are unreachable until it returns. A
  hub holds a sensor's value as of the last inventory change, which is not a time series.
- Follow-ups: whether the exception over the peer link ends once no PHP hub is left in the mesh.

## Enforcement

The benchmark of Q-1 measures stored measurements per second per node.

Tests in `crates/imedge-node/tests/metrics_stay_local.rs` cite this ADR with `Verifies:`:

- `no_measurement_reaches_a_peer_link` fails when a measured value reaches a peer link unasked,
  outside the column of clause 7. It also fails when a further measured value of a scenario
  reaches an inventory record without a decision. `a_measurement_sent_over_the_link_is_found`
  shows that the check finds a measured value on the link.
- `no_measurement_but_the_sensor_value_reaches_the_hub_link` fails when a message the node starts
  carries a measured value over the hub link outside the field `value` of the record
  `entity_sensor`. The answers to a query of clause 5 are excepted.
  `a_measurement_planted_in_another_record_on_the_hub_link_is_found` shows that its check finds a
  measured value on the hub link.

Further tests that cite this ADR, by file:

- `crates/imedge-adapter-rest/tests/special.rs`:
  `a_token_reads_the_measurements_of_its_tenants_target_from_its_node`,
  `a_file_of_the_hubs_own_store_is_read_by_its_recorded_tenant_alone`;
- `crates/imedge-adapter-rrd/tests/php_parity.rs`:
  `the_same_measurements_give_the_same_files_as_the_php_node`;
- `crates/imedge-adapter-rrd/tests/store.rs`:
  `the_store_creates_files_in_the_layout_of_today_and_writes_batches`;
- `crates/imedge-app/src/calls.rs`: `the_hub_reads_its_own_stores_and_calls_the_nodes_for_the_rest`;
- `crates/imedge-app/src/collect.rs`: `a_poll_maps_raw_values_into_the_metric_store`;
- `crates/imedge-app/src/metric_store.rs`: `a_full_store_drops_measurements_and_counts_them`,
  `a_collector_is_not_blocked_by_a_full_channel_or_a_hanging_store`,
  `the_writer_takes_batches_and_counts_a_refused_one`;
- `crates/imedge-hub/tests/calls.rs`:
  `a_token_reads_the_measurements_graphs_and_jobs_of_its_node_over_the_hub`;
- `crates/imedge-hub/tests/icinga.rs`:
  `the_hub_keeps_icinga_performance_data_for_the_tenant_of_its_target`;
- `crates/imedge-node/src/config.rs`: `the_measurements_go_to_the_store_the_snmp_feature_names`;
- `crates/imedge-node/tests/service.rs`:
  `the_node_stops_the_rrdcached_of_its_metric_store_and_starts_again`.
