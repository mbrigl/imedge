# DAT-icinga-measurements-optionally-to-clickhouse: The hub exports the measurements of Icinga to ClickHouse only when configured

- **Status:** 🟢 accepted
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the export of the hub's measurements to ClickHouse, the adapter `crates/imedge-adapter-clickhouse/`, its settings and its password in the hub's configuration, and the bans of deny.toml for the export's crates

## Context

The hub stores the performance data of Icinga 2 in a metric store of its own, in RRD files. An
operator wants to analyse these measurements in ClickHouse over long periods. RRD files
consolidate old values, so they cannot serve that analysis.

[DAT-metrics-local-sensor-value-travels §4](DAT-metrics-local-sensor-value-travels.md) keeps the
measurements of edge nodes on their node and off every link to a hub. Its clause 7 lets one value
through: the current value of a sensor in its inventory record. It leaves the measurements of
Icinga out of scope, which the hub stores itself. So the hub holds no measurement of an edge node
that it could export, and the export must not open such a path.

Forces at play:

- Q-1: the export must not slow the RRD path of the hub's metric store.
- Q-2: the export must add no crate that compiles C and link no system library
  ([SEC-no-system-libraries](SEC-no-system-libraries.md)).
- The password of the export is a secret of the hub, like the database password of the MySQL mode.
  Q-4 names SNMP credentials only, but the same care applies: no log, no URL.
- [OPS-one-crate-per-port §6](OPS-one-crate-per-port.md) chooses `reqwest` without default
  features and with rustls on `ring` for HTTP clients.
- The overload rule: a full queue drops the oldest batch and counts it, and the RRD files lose
  nothing.

ClickHouse offers two interfaces. The HTTP interface listens on port 8123, or 8443 with TLS. It
takes the user and password in the headers `X-ClickHouse-User` and `X-ClickHouse-Key`. The native
protocol listens on port 9000 or 9440 and needs a client of its own.

The crates checked on 2026-11-30:

- `clickhouse` 0.15.3 of 2026-10-13, the official client of ClickHouse Inc. It speaks HTTP over
  `hyper` with `RowBinaryWithNamesAndTypes`. Its feature `rustls-tls` selects `aws-lc-rs`, and
  `native-tls` and `zstd` link C. Built without default features, with `lz4`, `rustls-tls-ring`,
  and `rustls-tls-webpki-roots`, only `ring` compiles C. A CA of the operator then needs a hyper
  client of the hub's own behind the sealed trait `HttpClient`, which its documentation says will
  change.
- `reqwest` 0.13.5 of 2026-09-08. Built without default features, with `rustls-no-provider` and
  `rustls` on `ring`, only `ring` compiles C. It brings `openssl-probe`, which only finds
  certificate paths and compiles nothing. The workspace builds the export on `reqwest` 0.12, as
  the client of the Icinga API does.
- For the native protocol, `klickhouse` 0.16.0 of 2026-10-12 and `clickhouse-arrow` 0.2.1 of
  2025-12-14.

## Decision

We will let the hub export the measurements of its own metric store to ClickHouse over HTTP,
only when an operator configures it.

1. **Data.**
   - The export may carry only the measurements that the hub's own metric store takes: the
     performance data of Icinga 2.
   - No measurement of an edge node may reach ClickHouse through the hub.
   - No inventory record may reach ClickHouse.
   - The current value of a sensor that
     [DAT-metrics-local-sensor-value-travels §7](DAT-metrics-local-sensor-value-travels.md) lets
     reach the hub must not reach ClickHouse either. In SQLite mode it is the field `value` of the
     record `entity_sensor`, and in MySQL mode the column `sensor_value`.
2. **Opt-in.**
   - The export must be off by default.
   - The hub must open no connection to ClickHouse unless its configuration names an export.
   - Every build of `imedge-hub` must carry the export, and no Cargo feature may gate it.
3. **Sink beside the metric store.**
   - The Icinga ingest must hand each measurement to the metric store first and to the export
     second.
   - The export must never block or slow the ingest or the metric store.
   - The export must hold its batches in a bounded queue in memory, and nowhere on disk.
   - When the queue is full, the export must drop its oldest batch, count it, and log the count.
4. **Transport.**
   - The export must send each batch as one request of `INSERT INTO <database>.<table> FORMAT
     JSONEachRow` to the HTTP interface of ClickHouse.
   - The adapter `imedge-adapter-clickhouse` must send it through `reqwest` of
     OPS-one-crate-per-port §6, with rustls on `ring`.
   - The adapter must not depend on a ClickHouse client crate or on the native protocol.
   - Only the composition crate of the hub may wire the adapter.
5. **TLS.**
   - The export must use HTTPS, unless the host of its URL is a loopback address.
   - The hub must refuse to start with an `http` URL whose host is not a loopback address.
   - The adapter must verify the server's certificate against the CA file that the configuration
     names, or against the system's trust store when it names none.
6. **Credentials.**
   - The configuration must name the user of the export and a file that holds its password.
   - The password file must belong to the hub's service user and have the mode 0600 or 0400.
   - The hub must refuse to start when the password file belongs to another user, or is readable
     by its group or by others.
   - The adapter must send the user and the password only in the headers `X-ClickHouse-User` and
     `X-ClickHouse-Key`, and never in the URL.
   - The password must never reach a log, an error message, or a metric of the hub.
   - The runbook must tell the operator to grant the ClickHouse user of the export only the right
     to insert into its table.
7. **Delivery.**
   - The export must retry the batch at the head of its queue on a failed connection, a timeout,
     or an answer of status 5xx.
   - The pause between retries must grow.
   - On an answer of status 4xx, the export must drop the batch, count it, and log the answer of
     ClickHouse.
   - Each batch must carry one `insert_deduplication_token` across all its retries.
   - The export must deliver each measurement at least once while it holds the batch.
   - The table's deduplication window turns a repeated delivery into one row.
8. **Table.**
   - Each measurement must be one row with these columns:
     - `time`, `DateTime64(3, 'UTC')`: the time of the measurement;
     - `hub`, `UUID`: the node UUID of the exporting hub;
     - `host`, `String`: the Icinga host of the check;
     - `service`, `String`: the Icinga service of the check, empty for a host check;
     - `metric`, `String`: the label of the performance data;
     - `value`, `Float64`: the measured value;
     - `unit`, `LowCardinality(String)`: the unit of the performance data, empty when it has none.
   - The operator must create the table; the hub must issue no DDL.
   - The architecture overview must hold a reference DDL of the table: `MergeTree`, partitioned by
     month of `time`, ordered by `host`, `service`, `metric`, and `time`, with a deduplication
     window above zero.
   - A later change may add a column with a default; it must not rename, retype, or remove one
     without an ADR.

**Out of scope:**

- measurements of edge nodes, and any export from an edge node;
- reads of ClickHouse by the hub or by REST;
- the retention and the replication of the table, which the operator sets in ClickHouse;
- the InfluxDB streamer of the PHP metrics feature;
- a tenant column, which the metric store of the hub does not know yet.

## Latitude

- The size of a batch, the flush interval, the bound of the queue, the timeouts, and the pauses
  between retries. They need no ADR.
- The default names of the database and the table. They need no ADR.
- Compression of the request body by a pure Rust codec, and ClickHouse settings sent with a
  request, such as `async_insert`. They need no ADR while
  [SEC-no-system-libraries](SEC-no-system-libraries.md) holds.
- A client certificate of the hub towards ClickHouse. It needs no ADR.

## Alternatives considered

- **The crate `clickhouse` 0.15.3.** It is the official client, with typed rows, checks of the
  table's columns, and LZ4. Its TLS features select `aws-lc-rs` by default, and a CA of the
  operator needs a hyper client behind a sealed trait marked to change. It brings a second HTTP
  stack beside `reqwest`. It is before 1.0 and breaks its interface in minor versions. The export
  needs one insert statement, which `reqwest` sends.
- **The native protocol, through `klickhouse` or `clickhouse-arrow`.** It is faster for large
  volumes. It adds a protocol stack and a crate maintained by few people for a flow that HTTP
  batches carry.
- **`RowBinary` in place of `JSONEachRow`.** It is smaller and faster to parse. The export would
  encode a binary format by hand, and a mistake shows only as wrong values. The volume of Icinga
  performance data does not need it.
- **A Cargo feature for the export.** It keeps the code out of builds without it. The export
  compiles no C and links no system library, and the build matrix of the hub would grow from two
  to four.
- **A spool on disk while ClickHouse is unreachable.** It loses nothing in a long outage. It adds
  disk writes and a store of its own beside the RRD files, which keep every measurement anyway.
- **The hub creates the table.** It saves the operator a step. The hub's user would need DDL
  rights, and the operator's choices of retention and replication would compete with the hub's.
- **One column per metric.** It reads well for one check. Every new check would change the table.
- **Exporting the measurements of edge nodes through the hub.** It would send every measurement
  over the hub link, against
  [DAT-metrics-local-sensor-value-travels §4](DAT-metrics-local-sensor-value-travels.md).

## Sources / Prior art

- [ClickHouse, HTTP interface](https://clickhouse.com/docs/interfaces/http): ports 8123 and 8443,
  credentials in Basic authentication, URL parameters, or the headers `X-ClickHouse-User` and
  `X-ClickHouse-Key`; the documentation advises against URL parameters.
- [ClickHouse, native interface](https://clickhouse.com/docs/interfaces/tcp).
- [ClickHouse, format JSONEachRow](https://clickhouse.com/docs/interfaces/formats/JSONEachRow).
- ClickHouse, deduplicating inserts on retries:
  <https://clickhouse.com/docs/guides/developer/deduplicating-inserts-on-retries>.
  It describes `insert_deduplication_token`, and `non_replicated_deduplication_window`, which is 0
  by default.
- ClickHouse, insert settings:
  <https://clickhouse.com/docs/reference/settings/session-settings/insert>.
- [`clickhouse` 0.15.3 on docs.rs](https://docs.rs/crate/clickhouse/0.15.3) and its
  [repository](https://github.com/ClickHouse/clickhouse-rs): features, `HttpClient`, and the
  CHANGELOG of 0.15.0 to 0.15.3.
- [`reqwest` 0.13.5 on docs.rs](https://docs.rs/crate/reqwest/0.13.5/features): the features
  `rustls` with `aws-lc-rs` and `rustls-no-provider`.
- [`klickhouse` 0.16.0](https://docs.rs/crate/klickhouse/0.16.0) and
  [`clickhouse-arrow` 0.2.1](https://docs.rs/crate/clickhouse-arrow/0.2.1).
- The crates.io API on 2026-11-30 for the versions and dates above.
- `cargo tree -i cc` on 2026-11-30, in a scratch crate, for `clickhouse` 0.15.3 with `lz4`,
  `rustls-tls-ring`, and `rustls-tls-webpki-roots`, and for `reqwest` 0.13.5 with
  `rustls-no-provider` and `rustls` on `ring`: `ring` alone compiles C in each.

## Consequences

- Positive:
  - An operator analyses the measurements of Icinga over long periods, at full resolution.
  - The default hub opens no outbound flow of measurements.
  - The export adds no crate that compiles C. It uses the HTTP client that
    OPS-one-crate-per-port §6 already chooses.
  - The ClickHouse user of the export can insert and do nothing else.
- Negative / trade-offs:
  - A long outage of ClickHouse loses the oldest batches; the RRD files still hold them.
  - The operator creates the table from the reference DDL before the first export.
  - `JSONEachRow` costs more bytes and CPU than a binary format.
  - Exact once needs the deduplication window in the table.
  - deny.toml keeps `aws-lc-rs` banned, since `reqwest` can select it.
- Follow-ups:
  - A tenant column, once the hub's metric store knows the tenant of a check.
  - An export of edge measurements, should an operator ask for one, needs an ADR that supersedes
    DAT-metrics-local-sensor-value-travels.

## Enforcement

Tests cite this ADR with `Verifies:`:

- An integration test runs ClickHouse in a rootless Podman container. It asserts that the table
  holds every measurement of the hub's metric store with its time, in the columns of clause 8:
  `clickhouse_holds_the_measurements_the_hub_took_in_the_table_of_the_reference_ddl` in
  `crates/imedge-hub/tests/clickhouse_server.rs`.
- A test of the queue with a fake sink in the application crate asserts clause 3. A full queue
  drops the oldest batch and counts it, and the metric store still receives every measurement:
  `a_full_export_queue_drops_its_oldest_batch_and_the_store_takes_every_measurement` in
  `crates/imedge-app/src/performance.rs`.
- A test asserts that a hub without an export setting opens no connection to a listening fake
  ClickHouse (clause 2): `a_hub_without_the_export_setting_opens_no_connection_to_clickhouse` in
  `crates/imedge-hub/tests/clickhouse.rs`.
- A test asserts that the hub refuses an `http` URL with a host that is not a loopback address
  (clause 5):
  `the_export_to_clickhouse_reads_its_section_and_refuses_plain_http_beyond_the_loopback` in
  `crates/imedge-hub/src/config.rs`.
- A test runs a fake ClickHouse over HTTPS. The adapter accepts its certificate of the configured
  CA file and refuses one of another CA (clause 5): `the_adapter_trusts_the_configured_ca_alone`
  in `crates/imedge-adapter-clickhouse/tests/export.rs`.
- A test asserts that the hub refuses to start with a password file of mode 0640 or 0604. It also
  refuses one that belongs to another user (clause 6):
  `the_hub_refuses_a_password_file_of_the_export_open_to_others` in
  `crates/imedge-hub/tests/clickhouse.rs`.
- A test asserts that a request carries the user and the password only in the headers. The
  secrets search finds the password in no log line (clause 6):
  `a_batch_is_one_insert_with_its_token_and_the_credentials_in_headers_alone` in
  `crates/imedge-adapter-clickhouse/tests/export.rs`.
- A test asserts the retry on 5xx with one token, and the drop on 4xx (clause 7):
  `an_answer_of_5xx_or_none_is_sent_again_and_one_of_4xx_is_refused` in
  `crates/imedge-adapter-clickhouse/tests/export.rs`.
- The architecture test asserts that only the composition crate of the hub depends on
  `imedge-adapter-clickhouse` (clause 4): `only_the_hub_wires_the_export_to_clickhouse` in
  `crates/imedge-node/tests/architecture.rs`.
- Further tests that cite this ADR, by file:
  - `crates/imedge-adapter-clickhouse/src/lib.rs`:
    `the_time_of_a_row_is_its_utc_text_with_milliseconds`,
    `a_batch_is_one_line_of_json_per_measurement_in_the_columns_of_the_table`,
    `an_answer_is_redacted_before_it_is_cut`,
    `the_user_is_replaced_where_it_is_a_word_of_its_own`, `the_settings_show_no_credential`,
    `the_url_is_https_or_plain_http_to_the_loopback_and_holds_no_credential`,
    `a_database_or_table_is_a_plain_name`;
  - `crates/imedge-adapter-rrd/tests/store.rs`:
    `the_store_reports_the_values_it_took_and_none_it_refused`;
  - `crates/imedge-app/src/export.rs`: `each_measurement_becomes_one_row_with_its_time_and_unit`,
    `a_full_queue_drops_its_oldest_batch_and_counts_it`,
    `the_queue_holds_its_batches_while_clickhouse_is_unreachable_and_sends_them_after`,
    `a_refused_batch_is_dropped_and_counted`, `the_pause_between_retries_grows_to_its_bound`,
    `a_batch_that_does_not_fill_is_sent_after_its_wait`, `the_stop_ends_a_pause_between_retries`;
  - `crates/imedge-app/src/performance.rs`: `the_export_gets_only_the_values_the_store_took`;
  - `crates/imedge-hub/src/icinga.rs`:
    `a_password_file_is_read_from_the_file_checked_and_never_through_a_link`,
    `the_password_file_of_the_export_is_the_hubs_users_alone`;
  - `crates/imedge-hub/tests/clickhouse.rs`:
    `the_hub_exports_what_its_store_takes_and_holds_it_while_clickhouse_is_away`,
    `a_full_queue_drops_the_oldest_batch_and_the_store_keeps_every_measurement`.

`scripts/check-build.sh` fails when `cargo tree -i cc` lists a crate other than `ring` and
`libsqlite3-sys`. `cargo deny check` fails on a banned crate.

**Not mechanically decidable:** no test of the export can show that the hub's metric store holds
no measurement of an edge node. DAT-metrics-local-sensor-value-travels and its tests of the peer
link and the hub link decide that.
