# DAT-central-store-own-schema: The hub keeps the central inventory in an embedded SQLite database with a schema of its own

- **Status:** 🟢 accepted
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the SQLite adapter of the inventory repository and the configuration source, its schema and migrations, and the import from the MySQL database of a PHP hub

## Context

The PHP hub keeps the central inventory, targets, credentials, and tenants in MySQL or MariaDB,
in the schema of `inventory-feature`. The Icinga Web 2 module reads and writes that database
directly ([target architecture](../reference/de/zielarchitektur.md)). The PHP hub has no high
availability. The hub became Rust in step 2 of the migration, for installations whose edge nodes
all run Rust ([API-mixed-operation-compatible](API-mixed-operation-compatible.md)). An
installation with Icinga Web 2 runs the hub on the PHP hub's MySQL database
([DAT-mysql-mode-ends-with-rest](DAT-mysql-mode-ends-with-rest.md)). This ADR decides the default
store of every other installation. MySQL or MariaDB is not that default; it stays only the
optional compatibility mode for today's Icinga Web 2, compiled in only through an explicit Cargo
feature.

**What the store holds.** Inventory records, targets, credentials, tenants, nodes, discovery
rules and candidates, places, racks, devices, RRD file entries, reference data, and the stream
position of each node. The PHP schema has about 40 tables in eight areas, with few foreign keys
and a tenant column on most objects ([central schema](../../schema/php-hub/central-schema.md)).
Measurements stay in RRD files on the nodes
([DAT-metrics-local-sensor-value-travels](DAT-metrics-local-sensor-value-travels.md)), so the
store holds no time series.

**The workload.** One hub process writes; it has no high availability (Non-Goals). It writes
batched upserts from the change streams of up to 100 edge nodes, in order per node. Q-6 asks for
1,000 changes per second and about 200,000 targets. After an outage of up to 72 hours, the edge
nodes send their buffers, and the hub catches up above that rate. The hub reads for the REST
interface with filters, joins, search, paging, and tenant scoping. It hands each edge node only
the targets and credentials of its assignment and tenant (G-9). It takes backups while it runs,
migrates its schema, and encrypts the credentials at rest (Q-4).

**The forces.**

- G-4: after the import, the Rust hub holds the same inventory records, targets, and tenants as
  the PHP hub. A relational schema maps the PHP tables one to one.
- G-7: clients use the hub through REST, without SQL terms. REST serves Grafana and scripts, and
  every read and write of today's Icinga Web 2 module, for the module's later move. The store
  answers all of those queries. No client but the hub opens the store, so no other program reads
  its format.
- Q-1: the hub stores at least as many changes per second as the PHP hub on the same hardware.
  The baseline benchmark measured the PHP hub at 19,169 changes per second on 2026-11-29. That
  figure is context; clause 17 compares with the PHP figure of the same window. The judgement is
  strict: no tolerance below the PHP figure.
  One batched writer serves it, as the PHP hub's ingest batches. WAL lets the reads of REST run
  beside that writer.
- Durability: the position the hub asks from acknowledges every change up to it, and the edge node
  may then trim them ([API-hub-link-protocol §8](API-hub-link-protocol.md)).
  In WAL mode, `synchronous=NORMAL` lets a power loss or an operating system crash roll back the
  last commits.
  A position acknowledged from such a commit would lose changes the edge node no longer holds. So
  every ingest commit must reach the disk before the hub acknowledges it. `synchronous=FULL` syncs
  the WAL at each commit; batched commits spread that sync over many changes, and the benchmark of
  Q-1 judges what it costs
  ([pragma synchronous](https://www.sqlite.org/pragma.html#pragma_synchronous)).
- Q-2: static musl binaries without shared libraries. Only `ring` and `libsqlite3-sys` may
  compile C code ([SEC-no-system-libraries](SEC-no-system-libraries.md)). Any other crate that
  compiles C or C++ needs a change of the specification.
- Q-4: credentials never rest in plain text on a hub in this mode.
- The mission asks for fewer moving parts. A database server adds a service per installation and
  serves no client but the hub.
- [ARC-roles-and-protocol-crates](ARC-roles-and-protocol-crates.md) keeps the store
  behind the inventory repository and the configuration source. A later store replaces one
  adapter.
- [DAT-embedded-store-replaces-redis](DAT-embedded-store-replaces-redis.md) puts the state store
  of every node into redb, a key-value store without a query language.

**The evaluation.** Each candidate was judged on fit to the workload, operating cost, Q-2, crate
maturity, backup, and query capability for the REST interface. The versions are those published
on 2026-11-30.

- SQLite fits a store that one server process owns. Its authors name this use: the server
  serializes the requests, so one writer is no limit
  ([appropriate uses](https://www.sqlite.org/whentouse.html)). WAL mode lets readers and the one
  writer proceed together ([WAL](https://www.sqlite.org/wal.html)). `VACUUM INTO` and the backup
  API copy a live database consistently. The bundled source is the one C crate Q-2 already
  allows. SQLite 3.54.1 is the current release; `libsqlite3-sys` 0.40 and `sqlx` 0.9.1
  bundle an SQLite source, whose version this evaluation did not check.
- A server database fits many clients over a network, which this hub does not have.
- Pure Rust stores are key-value stores, or not yet production ready, as the alternatives below
  record.

## Decision

We will keep the central inventory of a Rust hub by default in an embedded SQLite database with a
schema this project owns.

1. The central inventory must include targets, credentials, and tenants.
2. The hub must open one SQLite database file in its state directory.
3. Only the hub process may open the file while the hub runs, and only the service user may read
   it.
4. The hub must run SQLite in WAL mode with one writing connection and a pool of reading
   connections.
5. The hub must write changes in batched transactions.
6. The schema must change only through the project's migrations.
7. The schema must keep every entity and every tenant column of the `inventory-feature` schema at
   the analysed commit.
8. A backup command must write a consistent copy of the database while the hub runs.
   - The command must ask the running hub for the copy, and the hub must write it.
   - While no hub runs, a command of the hub's program may open the file and copy it.
9. An import command must read the MySQL database of a PHP hub and write the SQLite database.
   An operator may run it before shadow operation and once more at the switch in step 2. Each run
   must write into an empty database.
   The switch discards the shadow import, so the hub's data comes from the one import at the switch.
10. The import must never write to the database of the PHP hub, so the rollback finds it unchanged.
11. The hub must encrypt each credential before it writes it, in the import and in every other
    write.
12. The import must refuse a target database that already holds inventory.
13. The repository must keep its SQL portable to PostgreSQL where SQLite allows it.
14. The build must compile SQLite only from the source that `libsqlite3-sys` bundles.
15. The build must not enable the loading of SQLite extensions.
16. A reading connection must not hold a read transaction beyond the one request it serves.
17. The hub must store at least as many changes per second in the central database as the PHP
    hub (Q-1). The benchmark must measure both back to back in one quiet window on the same
    hardware. A figure below the PHP figure is a finding that must be resolved, not a tolerance.
18. The writer must commit the stream position of each node in the same transaction as that
    node's changes.
19. The writing connection must run SQLite with `synchronous=FULL`. The hub must acknowledge a
    stream position only after the transaction that holds it has committed.

**Out of scope:**

- high availability of the hub;
- the optional MySQL mode, which
  [DAT-mysql-mode-ends-with-rest](DAT-mysql-mode-ends-with-rest.md) decides, and
  the Cargo feature that compiles the MySQL client in;
- where the key of the credentials lives, which
  [SEC-hub-credential-key-in-file](SEC-hub-credential-key-in-file.md) decides.

## Latitude

- The SQL client crate is the one [OPS-one-crate-per-port](OPS-one-crate-per-port.md)
  names; this decision needs only bundled SQLite through `libsqlite3-sys`.
- How the schema stores the fields of an inventory record, as columns or as JSON text, needs no
  ADR.
- How search works, by index, by `LIKE`, or by the full-text module of the bundled source, needs
  no ADR.

## Alternatives considered

- **PostgreSQL** (current major 19) — strong SQL and a mature pure Rust client
  (`tokio-postgres` 0.7, `sqlx`). The client keeps Q-2. But every installation gains a server to
  install, upgrade, back up, and secure, and that server serves one client. It is the path for
  high availability later; clause 13 keeps that path open.
- **PostgreSQL and SQLite side by side** — every migration and query twice, with no client that
  needs the second one today.
- **MySQL or MariaDB as the default** — excluded by the maintainer. It stays the compatibility
  mode for Icinga Web 2.
- **redb, as on the edge nodes** (5.0) — pure Rust, ACID, MVCC with one writer, stable file
  format, already in the build. But it is a sorted key-value map. Filters, joins, secondary
  indexes, search, paging, schema migrations, and backup are hand-built for about 40 tables. G-4
  then compares through code of this project and not through a query.
- **fjall** (3.1) — pure Rust LSM tree with keyspaces and serializable transactions. It has the
  gaps of redb, its README describes no backup, and it names no production user.
- **Turso, the Rust rewrite of SQLite** (`turso` 0.8.4) — not at 1.0, not fully compatible with
  SQLite, encryption at rest experimental. Its README advises independent backups until 1.0. Its
  core depends on `aegis`, which compiles C by default, so it breaks Q-2 as well. It is the
  candidate to weigh again at 1.0, since it would remove the C of SQLite.
- **libSQL** — a C fork of SQLite with replication. It compiles C outside `libsqlite3-sys`, so it
  needs a change of Q-2. Nothing here needs its replication yet.
- **SQLCipher for file encryption** — `libsqlite3-sys` bundles it only with OpenSSL, which
  [SEC-no-system-libraries](SEC-no-system-libraries.md) bans. Clause 11 encrypts the credential
  columns instead.
- **DuckDB** (`duckdb` crate 1.x) — C++, so it needs a change of Q-2. It is built for analytical
  reads; its optimistic concurrency fails conflicting row updates and asks for a retry. The
  workload is many small upserts.
- **sled** — beta by its own README, file format to change before 1.0, last release 0.34.7 in
  2024.
- **GlueSQL** (0.21) — a pure Rust SQL engine over pluggable storage, redb among them. It is young
  and little used, with about 220,000 downloads against the hundreds of millions of the SQLite
  crates.
- **SurrealDB embedded** (4.0) — Business Source License 1.1, not an open source licence, and a
  large dependency tree for one store.
- **RocksDB or LMDB** (`rocksdb`, `heed`) — key-value stores in C++ or C. They have the gaps of
  redb and need a change of Q-2.

## Sources / Prior art

- SQLite: [appropriate uses](https://www.sqlite.org/whentouse.html),
  [write-ahead logging](https://www.sqlite.org/wal.html),
  [backup API](https://www.sqlite.org/backup.html),
  [`VACUUM INTO`](https://www.sqlite.org/lang_vacuum.html),
  [release history](https://www.sqlite.org/changes.html)
- `libsqlite3-sys` features:
  <https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/Cargo.toml>,
  [`sqlx` 0.9.1 features](https://docs.rs/crate/sqlx/latest/features),
  [crates.io API](https://crates.io/api/v1/crates/sqlx) for versions and dependencies
- [PostgreSQL versioning policy](https://www.postgresql.org/support/versioning/)
- [redb](https://github.com/cberner/redb), [fjall](https://github.com/fjall-rs/fjall),
  [sled](https://github.com/spacejam/sled)
- [Turso](https://github.com/tursodatabase/turso),
  [`aegis` crate](https://docs.rs/crate/aegis/latest)
- [DuckDB concurrency](https://duckdb.org/docs/2.0/connect/concurrency.html)
- [SurrealDB licence](https://github.com/surrealdb/surrealdb/blob/main/LICENSE),
  [GlueSQL](https://github.com/gluesql/gluesql)
- [Central schema of the PHP hub](../../schema/php-hub/central-schema.md)
- [Target architecture, sections 2 and 11](../reference/de/zielarchitektur.md)

## Consequences

- Positive: no database server per installation; an all-in-one host needs no further service.
- Positive: SQL covers the filters, joins, and paging of the REST interface. G-4 compares two
  relational schemas.
- Positive: backup is one command; the hub owns its schema; credentials rest encrypted.
- Positive: Q-2 holds without a change of the specification.
- Negative / trade-offs: SQLite compiles C into the binary, as
  [SEC-no-system-libraries](SEC-no-system-libraries.md) allows.
- Negative / trade-offs: one writer serializes all ingest. The catch-up after an outage of the
  hub is bounded by that writer and by the size of its batches.
- Negative / trade-offs: each ingest commit waits for a sync of the WAL, so larger batches must
  carry the throughput of clause 17.
- Negative / trade-offs: a read transaction that stays open keeps the WAL from its checkpoint, and
  the file grows; clause 16 bounds that.
- Negative / trade-offs: the database file lies on a local filesystem, since WAL needs shared
  memory.
- Negative / trade-offs: high availability later needs replication of the file or the
  PostgreSQL adapter.
- Negative / trade-offs: operators cannot query the database with SQL from another host; REST
  serves them.
- Negative / trade-offs: Icinga Web 2 cannot read an SQLite database; an installation with Icinga
  Web 2 runs the MySQL mode.
- Negative / trade-offs: the import reads MySQL through the MySQL client, so only a build with the
  Cargo feature of the MySQL mode carries it. A build without the feature refuses the import and
  names the feature.
- Follow-ups: Turso at 1.0, weighed against Q-2 and this decision.

## Enforcement

Integration tests cite this ADR with `Verifies:`. They assert:

- an imported MySQL database of a PHP hub yields the same inventory, targets, and tenants:
  `a_php_hubs_database_and_its_import_hold_the_same_inventory` in
  `crates/imedge-hub/tests/import.rs`;
- every credential in the database is encrypted, after the import and after a write through the
  hub: `the_store_writes_the_snapshot_once_with_each_secret_sealed` in
  `crates/imedge-adapter-sqlite/tests/import.rs`,
  `a_credential_is_sealed_in_the_database_and_its_copy_and_opens_after_a_restart` in
  `crates/imedge-adapter-sqlite/tests/credentials.rs`, and
  `an_admin_token_writes_targets_and_credentials_and_no_secret_leaves_the_hub` in
  `crates/imedge-hub/tests/credentials.rs`;
- the import refuses a non-empty target database:
  `an_import_into_a_database_that_holds_inventory_is_refused` in
  `crates/imedge-hub/tests/import.rs`;
- the database of the PHP hub is unchanged after the import:
  `the_command_imports_a_php_hubs_database_and_reports_what_it_keeps_otherwise` in
  `crates/imedge-hub/tests/import.rs`;
- a backup taken while the hub writes opens and holds the same inventory, and the hub writes it:
  `the_backup_of_a_running_hub_is_written_by_the_hub` in `crates/imedge-hub/tests/store.rs`, and
  `a_copy_taken_while_the_store_writes_opens_and_is_consistent` in
  `crates/imedge-adapter-sqlite/tests/store.rs`;
- the database file is readable by the service user only:
  `the_database_its_wal_its_lock_and_its_copy_are_the_users_alone` in
  `crates/imedge-adapter-sqlite/tests/store.rs`;
- a second hub refuses to open a database file that a running hub holds:
  `a_second_hub_on_the_same_database_refuses_to_start_naming_it` in
  `crates/imedge-hub/tests/store.rs`, and `a_second_store_on_a_held_database_is_refused_naming_it`
  in `crates/imedge-adapter-sqlite/tests/store.rs`.

The build script `scripts/check-build.sh`, tested by `scripts/test-check-build.sh`, asserts:

- `libsqlite3-sys` builds with its bundled source;
- no feature that loads SQLite extensions is enabled;
- `cargo tree -i cc` lists only `ring` and `libsqlite3-sys`.

The test `the_bundled_sqlite_cannot_load_an_extension` in
`crates/imedge-adapter-sqlite/tests/store.rs` asserts the same of the built library.

Two further tests hold clauses 18 and 19:

- A test of the SQLite adapter asserts that the writing connection reports `synchronous` as FULL,
  the value 2 of the pragma: `the_writing_connection_syncs_each_commit` in
  `crates/imedge-adapter-sqlite/tests/store.rs`.
- An integration test kills the hub's process during ingest. It asserts that the hub then asks
  from no position above the changes it committed, and that no change is lost or written twice:
  `the_hub_holds_the_records_of_the_nodes_state_store_across_restarts` in
  `crates/imedge-hub/tests/change_streams.rs`.

Further tests that cite this ADR, by file:

- `crates/imedge-adapter-admin/tests/admin.rs`: `the_command_receives_the_copy_the_hub_writes`,
  `no_hub_a_refusal_and_an_existing_file_are_told_apart`,
  `the_hub_reports_that_it_works_while_it_writes_the_copy`,
  `a_partial_copy_an_earlier_command_left_does_not_block_the_next`;
- `crates/imedge-adapter-php-mysql/src/import/mod.rs`: `an_address_takes_the_canonical_text_form`;
- `crates/imedge-adapter-php-mysql/src/import/records.rs`:
  `an_archive_reads_back_from_its_definition`;
- `crates/imedge-adapter-php-mysql/src/import/reference.rs`:
  `a_prefix_is_hex_of_the_octets_its_length_begins`,
  `a_range_takes_the_family_of_its_canonical_ends`,
  `a_range_that_shares_one_address_overlaps_and_an_adjacent_one_does_not`,
  `a_copy_of_a_range_is_left_out_and_an_overlap_is_a_conflict`,
  `a_country_list_of_many_ranges_takes_linear_time`;
- `crates/imedge-adapter-php-mysql/tests/import.rs`:
  `the_import_reads_a_database_of_version_14_whose_racks_have_no_tenant`;
- `crates/imedge-adapter-sqlite/src/lib.rs`: `migration_5_keeps_every_row_and_reference`,
  `migration_6_names_the_names_that_differ_only_in_case`,
  `migration_9_makes_site_names_unique_per_tenant_regardless_of_case`,
  `migration_10_keeps_the_discovery_and_the_reference_data`,
  `migration_10_names_the_names_of_rules_that_differ_only_in_case`,
  `a_lock_file_root_creates_goes_to_the_owner_of_the_state_directory`;
- `crates/imedge-adapter-sqlite/src/streams.rs`: `fields_read_back_as_written`;
- `crates/imedge-adapter-sqlite/tests/import.rs`:
  `a_snapshot_the_store_cannot_write_whole_leaves_nothing`,
  `the_row_of_the_hubs_own_first_start_is_no_inventory`;
- `crates/imedge-adapter-sqlite/tests/metric_files.rs`:
  `the_first_write_records_the_tenant_and_the_file_keeps_it`,
  `a_file_recorded_before_takes_a_tenant_at_the_first_write_only_where_it_has_none`,
  `a_file_of_no_one_takes_a_tenant_later_and_a_file_of_a_deleted_tenant_never`,
  `a_target_deleted_with_its_tenant_after_the_ingest_asked_gives_its_file_no_tenant`,
  `a_target_of_the_default_tenant_gives_its_file_the_default_tenant`,
  `a_reader_beside_the_running_hub_reads_the_written_files_and_writes_nothing`;
- `crates/imedge-adapter-sqlite/tests/places.rs`:
  `each_place_rack_and_device_is_written_and_read_with_its_placement`,
  `a_placement_changes_by_its_fields_and_goes_with_its_object`,
  `a_site_name_is_unique_within_its_tenant_regardless_of_case`,
  `a_drawing_is_kept_once_while_a_facility_names_it`,
  `a_drawing_whose_checksum_another_text_holds_is_refused`,
  `an_updated_placement_of_a_rack_carries_the_racks_tenant`,
  `an_update_of_a_missing_facility_keeps_no_drawing`;
- `crates/imedge-adapter-sqlite/tests/schema.rs`:
  `the_schema_keeps_every_entity_and_tenant_column_of_the_php_hub`;
- `crates/imedge-adapter-sqlite/tests/store.rs`:
  `an_empty_state_directory_gets_the_database_through_the_migrations_in_wal_mode`,
  `a_copy_refuses_a_file_that_exists_and_leaves_it_alone`,
  `a_stopped_store_is_copied_without_a_hub`,
  `a_lock_file_the_stopped_copy_creates_does_not_stop_the_next_start`,
  `a_lock_file_root_creates_for_the_stopped_copy_is_the_hub_users`,
  `a_node_registers_once_by_uuid_and_a_name_no_other_holds`;
- `crates/imedge-adapter-sqlite/tests/streams.rs`:
  `a_create_of_a_record_that_exists_keeps_it_and_the_stream_flows_on`,
  `an_entry_that_names_a_missing_definition_stops_its_node_alone`,
  `each_record_carries_the_tenant_of_its_target`,
  `a_create_under_the_target_of_another_tenant_stops_its_node_alone`,
  `a_create_of_a_node_of_a_tenant_under_a_target_without_one_stops_its_stream`;
- `crates/imedge-adapter-sqlite/tests/tenant_keys.rs`:
  `every_unique_key_of_a_table_bound_to_a_tenant_holds_its_tenant`,
  `a_key_that_does_not_keep_the_tenants_apart_fails_naming_its_table_and_index`;
- `crates/imedge-app/src/ingest.rs`:
  `entries_at_or_below_the_position_are_dropped_and_the_rest_written_in_order`,
  `a_stream_the_store_stopped_reads_on_once_the_error_is_cleared`,
  `the_submissions_of_several_links_share_a_batch`, `a_node_the_store_does_not_know_fails_alone`;
- `crates/imedge-hub/src/config.rs`:
  `the_source_of_an_import_is_the_section_store_mysql_of_a_file`;
- `crates/imedge-hub/tests/change_streams.rs`:
  `a_stopped_stream_reads_on_once_the_operator_cleared_its_error`,
  `a_create_under_the_target_of_another_tenant_stops_the_nodes_stream`;
- `crates/imedge-hub/tests/compare.rs`:
  `a_hub_in_sqlite_mode_on_the_import_fed_the_same_stream_differs_in_nothing`;
- `crates/imedge-hub/tests/hub_link.rs`:
  `an_edge_node_registers_by_uuid_and_name_and_a_known_one_stays`;
- `crates/imedge-hub/tests/import.rs`:
  `the_import_refuses_what_the_store_cannot_keep_and_writes_nothing`,
  `the_import_of_shadow_operation_leaves_the_php_hubs_own_files_out`,
  `an_import_during_the_ingest_reads_one_snapshot_and_the_edge_continues_at_its_position`,
  `the_import_keeps_the_hub_able_to_start`,
  `the_import_command_takes_a_database_a_rust_hub_in_mysql_mode_wrote`;
- `crates/imedge-hub/tests/store.rs`:
  `the_hub_creates_its_database_on_the_first_start_and_reports_ready`,
  `the_backup_of_a_stopped_hub_copies_the_database_itself`;
- `crates/imedge-hub/tests/switch.rs`:
  `a_php_hub_that_runs_again_before_the_swap_stops_the_switch_in_sqlite_mode`,
  `the_switch_in_sqlite_mode_imports_after_the_stop_into_a_database_that_replaces_the_shadow_one`.

**Not mechanically decidable:** that a commit survives a power loss. A test cannot cut the power
of the Dev Container. A copy of the files without the sync of the WAL models the operating system
only roughly. The pragma test holds the setting, and SQLite's documentation holds what FULL
promises.

**Not mechanically decidable:** clause 13, since SQLite allows SQL that PostgreSQL refuses and no
test of the suite runs PostgreSQL. A review judges each query of the repository. It flags a
construct only SQLite knows, unless SQLite offers no portable form.

**Not mechanically decidable:** clause 16 depends on how each read handler ends its transaction;
review holds it. The maintainer judges clause 17 by the baseline benchmark, run back to
back with the PHP hub in one quiet window. No test of the suite holds that window.
