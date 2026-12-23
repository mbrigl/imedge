# DAT-mysql-mode-ends-with-rest: The hub optionally runs on the PHP hub's MySQL database, without traps, Icinga ingest, or backup, until Icinga Web 2 uses REST

- **Status:** 🟢 accepted
- **Date:** 2026-12-07
- **Deciders:** Project maintainer
- **Applies to:** the MySQL adapter of the inventory repository and the configuration source, the store setting of the hub, the switch of the hub in MySQL mode, what a hub in MySQL mode serves, ingests, forwards, and backs up, and the end of the MySQL mode

## Context

The Icinga Web 2 module reads and writes the central MySQL or MariaDB database of the PHP hub
directly, in the schema of `inventory-feature`
([target architecture](../reference/de/zielarchitektur.md)). The Rust hub keeps its central
inventory by default in a store of its own
([DAT-central-store-own-schema](DAT-central-store-own-schema.md)), which Icinga Web 2 cannot read.
The default hub does not depend on Icinga Web 2, and the module later moves to the hub's generic
interface ([API-versioned-rest-management](API-versioned-rest-management.md)). Until then an
installation with today's Icinga Web 2 needs a Rust hub that works on the database the module
uses. This mode is compiled in only on explicit request, by a Cargo feature.

The MySQL mode drives much of the hub's complexity:

- every finding of the shadow operation has a variant per mode;
- the inventory repository has a second read for the mode, `every_nodes_records`;
- the mode has a race of REPEATABLE READ that SQLite mode does not have;
- the build script builds and tests the hub twice.

The mode exists for today's module alone, so it ends when the module no longer needs it. What it
carries is bounded by the same reason:

- REST stays off in MySQL mode
  ([API-versioned-rest-management §26](API-versioned-rest-management.md)), and the client reads
  the traps over REST.
- The PHP hub's schema records no tenant of an RRD file, so the files of the Icinga ingest would
  reach Icinga Web 2 without the tenant that SQLite mode records.
- The database server's own tools back up the database.

The specification states the end and these limits under *Constraints*. G-10 holds in SQLite mode
only. G-4 compares the central inventory of a Rust hub with the one of a PHP hub, in either mode.

## Decision

We will let the hub run optionally on the PHP hub's MySQL database, without traps, Icinga
ingest, or backup, until Icinga Web 2 uses REST.

1. A Cargo feature of the hub's composition crate compiles the MySQL mode in. The feature is off
   by default, and a build without it holds no MySQL adapter and no MySQL client.
2. A setting of the hub chooses the store: the hub's own store, the default, or MySQL. A hub built
   without the feature must refuse the setting MySQL with a message that names the feature.
3. In MySQL mode the hub reads and writes the tables and columns of the `inventory-feature` schema
   at the analysed commit as the PHP hub does. Icinga Web 2 thus keeps working.
4. In MySQL mode that schema is a shared interface with Icinga Web 2; it changes only through the
   migrations of `inventory-feature`.
5. In MySQL mode the hub needs no import: it takes over the database of the PHP hub as it is.
6. In MySQL mode the Rust hub must keep the single instance lock of the PHP hub.
   - The Rust hub must refuse to start while another hub's record in the table of instances is
     fresh, a PHP hub's included.
   - The PHP hub of the analysed commit checks nothing, so the switch must stop the PHP hub
     before it starts the Rust hub.
7. In MySQL mode a rollback stops the Rust hub and starts the PHP hub on the same database.
8. The hub reaches MySQL through the client that
   [OPS-one-crate-per-port](OPS-one-crate-per-port.md) chooses, without a system library.
9. **What the MySQL mode carries.**
   - The hub in MySQL mode must start no REST interface, as
     [API-versioned-rest-management §26](API-versioned-rest-management.md) says.
   - The hub in MySQL mode must ingest no performance data of Icinga 2 and must export none.
   - Its configuration must refuse each receiver of the Icinga ingest and the export beside the
     setting MySQL. It may keep the hub's own metric store, which the local socket answers for.
   - The hub in MySQL mode must read no trap stream of an edge node and must forward no trap.
   - The backup command of a hub in MySQL mode must write no backup. Its message must name the
     database and say that the tools of the database server back it up.
10. **The end of the MySQL mode.**
    - The MySQL mode must end once the Icinga Web 2 module uses the REST interface.
    - The operator must then import the database of each hub in MySQL mode into SQLite once, by
      the import of [DAT-central-store-own-schema §9](DAT-central-store-own-schema.md). The hub
      then runs in SQLite mode.
    - A release after the one that moves the module must drop the MySQL mode.
    - The plan of the module's move must name that release.
    - Dropping the mode must keep the import from a PHP hub and `imedge-hub compare`, so that an
      installation of the PHP hub can still move to the Rust hub.

**Out of scope:**

- the hub's own store, which [DAT-central-store-own-schema](DAT-central-store-own-schema.md)
  decides;
- encryption of the credential columns, which Icinga Web 2 writes in plain text today;
- the move of the Icinga Web 2 module to the REST interface;
- the release that drops the MySQL mode, which the plan of that move names;
- what of the MySQL adapter that release keeps for the import of a PHP hub's database, which
  [DAT-central-store-own-schema §9](DAT-central-store-own-schema.md) still needs;
- the local socket of the hub, which
  [API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md) gives to the MySQL
  mode alone, so that it ends with the mode.

## Latitude

None.

## Alternatives considered

- **The hub's own store only** — today's Icinga Web 2 module stops working until it moves to the
  generic interface, which a later plan builds.
- **MySQL only** — every installation then needs a database server, also one without Icinga
  Web 2.
- **The MySQL mode in every build, chosen by a setting** — the maintainer chose a Cargo feature,
  so that the default hub carries no MySQL code.
- **A copy of the hub's own inventory into MySQL for Icinga Web 2** — two stores to keep in step,
  and the module's writes would need a way back.
- **The optional MySQL mode with no end and no bound on what it carries** — the first rule, with
  clauses 1 to 8 alone. It did not stand: it named the end of the mode only as a follow-up, and it
  left open whether the mode gets the REST interface, the forwarding of traps, the Icinga ingest,
  and the backup. Clauses 9 and 10 settle both.
- **The MySQL mode as a permanent mode** — the build, the tests, and every later feature of the
  hub keep a variant per mode. The mode exists for today's module alone.
- **The MySQL mode gains the forwarding of traps and the Icinga ingest** — G-10 then holds in
  both modes. But the client reads the traps over REST, which MySQL mode does not serve. The PHP
  hub's schema records no tenant of an RRD file, so the files of the ingest would reach Icinga Web
  2 without the tenant that SQLite mode records. Each would be built and tested twice for a mode
  that ends.
- **A backup command of the hub in MySQL mode** — it would copy what the database server's own
  tools copy already, and it would need the server's credentials and locks.
- **The end at a fixed date** — a date can pass before the module moves, and the installations
  with Icinga Web 2 would lose their hub. The condition follows the module.
- **The end in the release that moves the module** — an operator then has no release that runs
  both the moved module and the import from the MySQL mode, and so no step between the two.
- **The end without an import** — the hub's inventory of the MySQL mode would be lost, or the
  operator would start again from the PHP hub's database, which the Rust hub has written since.

## Sources / Prior art

- `inventory-feature` at the analysed commit: `schema/` and its migrations
- `icingaweb2-module-imedge`: `library/Imedge/Db/DbFactory.php`, the forms that store objects, and
  `application/clicommands/DiscoveryCommand.php`
- [Target architecture, section 11](../reference/de/zielarchitektur.md)
- The MySQL mode as built: `StoreSection::check` and `IcingaSection::receiver` of
  `crates/imedge-hub/src/config.rs`, `crates/imedge-hub/src/mysql.rs`, and `back_up` of
  `crates/imedge-adapter-php-mysql/src/lib.rs`

## Consequences

- Positive: Icinga Web 2 keeps working unchanged, before and after the hub switches.
- Positive: the hub switch and its rollback are a stop and a start on the same database.
- Positive: the default build carries no MySQL client and no code of the PHP schema.
- Positive: the MySQL mode has an end, so its second adapter, its second read, and its second
  build go with a named release.
- Positive: traps, the Icinga ingest, the export, and the backup exist in SQLite mode alone, and
  each is built and tested once.
- Negative / trade-offs: the repository is built twice, once for the hub's own store and once for
  MySQL, until the release that drops the mode.
- Negative / trade-offs: the build script must build and test the hub with and without the
  feature until then.
- Negative / trade-offs: in MySQL mode the credentials stay in plain text in the central
  database, as Icinga Web 2 writes them.
- Negative / trade-offs: in MySQL mode the hub follows the upstream schema and its quirks; code
  that depends on it names `inventory-feature` as its source, as
  [`docs/CONVENTIONS.md`](../CONVENTIONS.md) says; that repository is MIT-licensed (the
  maintainer, 2026-11-29).
- Negative / trade-offs: an installation in MySQL mode gets no traps through the hub. An edge
  node keeps its traps within the bounds of its trap stream and drops them unread.
- Negative / trade-offs: an installation in MySQL mode stores no performance data of Icinga in
  the hub's metric store and exports none to ClickHouse.
- Negative / trade-offs: the operator backs up the database with the tools of its server, and the
  hub's state directory, with its CA and its token file, with the tools of the host. No command
  of the hub does either in MySQL mode.
- Negative / trade-offs: the comparison of the shadow operation leaves out the RRD files of each
  hub's own metric store in MySQL mode, which G-4 names as a known difference.
- Follow-ups:
  - protected credential columns, should the upstream schema offer them;
  - the plan of the module's move, which names the release that drops the MySQL mode and the
    runbook of the one import.

## Enforcement

Integration tests against MariaDB in the Dev Container cite this ADR with `Verifies:`. They
assert:

- in MySQL mode, the Rust hub writes the same rows as the PHP hub for the same change streams:
  `the_rows_of_the_golden_walks_equal_those_the_php_hub_writes_from_the_php_nodes_entries` in
  `crates/imedge-adapter-php-mysql/tests/streams.rs`, and
  `crates/imedge-contract-tests/hub-rows.py`;
- the reads and writes of the Icinga Web 2 module work against a database the Rust hub serves:
  `crates/imedge-contract-tests/shadow-hub.py` and `crates/imedge-contract-tests/switch-hub.py`;
- a second hub instance on the same database is refused:
  `a_second_rust_hub_on_the_same_database_is_refused` and
  `a_fresh_record_of_a_php_hub_refuses_the_start` in `crates/imedge-hub/tests/mysql.rs`;
- a rollback starts the PHP hub on the same database without loss:
  `the_switch_in_mysql_mode_stops_the_php_hub_first_and_the_rollback_keeps_the_rows` in
  `crates/imedge-hub/tests/switch.rs`, and `crates/imedge-contract-tests/switch-hub.py`;
- a hub in MySQL mode starts no REST interface and listens on no REST port:
  `a_hub_in_mysql_mode_starts_no_rest_interface` in `crates/imedge-hub/tests/mysql.rs`;
- a hub in MySQL mode asks no edge node for its trap stream:
  `a_hub_in_mysql_mode_asks_no_edge_node_for_its_trap_stream` in
  `crates/imedge-hub/tests/mysql.rs`;
- the backup command of a hub in MySQL mode writes nothing, and its message names the database:
  `the_backup_command_of_a_hub_in_mysql_mode_writes_nothing_and_names_the_database` in
  `crates/imedge-hub/tests/mysql.rs`.

A check of `scripts/check-build.sh`, tested by `scripts/test-check-build.sh`, asserts that the
hub built without the feature depends on no MySQL client. A test asserts that such a hub refuses
the setting MySQL: `a_hub_built_without_the_feature_refuses_the_setting_mysql` in
`crates/imedge-hub/tests/mysql.rs`, and
`without_the_feature_the_setting_mysql_is_refused_naming_it` in `crates/imedge-hub/src/config.rs`.
A test of the hub's configuration asserts that the setting MySQL refuses `[rest]`, each receiver
of the Icinga ingest, and the export. The same test asserts that the setting keeps the hub's own
metric store: `the_setting_mysql_needs_its_section_and_takes_no_rest` in
`crates/imedge-hub/src/config.rs`.

Further tests that cite this ADR, by file:

- `crates/imedge-adapter-php-mysql/src/configuration.rs`:
  `an_address_of_4_bytes_is_ipv4_and_one_of_16_ipv6`;
- `crates/imedge-adapter-php-mysql/src/lib.rs`: `a_database_shows_no_password`,
  `each_setting_that_may_lose_a_commit_is_named_with_its_value_and_the_value_it_needs`;
- `crates/imedge-adapter-php-mysql/tests/configuration.rs`:
  `each_node_receives_its_own_targets_and_the_credentials_they_use`,
  `a_credential_of_a_tenant_reaches_its_node_at_versions_14_and_15`;
- `crates/imedge-adapter-php-mysql/tests/mysql.rs`:
  `versions_14_and_15_open_and_keep_their_schema`,
  `another_version_or_no_schema_is_refused_and_named`,
  `nodes_register_as_the_php_hub_registers_them`,
  `the_hub_records_itself_as_the_php_hub_registers_a_node`,
  `the_hub_records_refreshes_and_stops_its_process`,
  `a_fresh_record_refuses_and_stale_ones_are_removed`, `of_two_hubs_that_start_at_once_one_runs`,
  `a_hub_whose_record_is_gone_records_itself_again_or_stops`,
  `a_database_that_does_not_answer_holds_up_the_stop_for_a_bounded_time`;
- `crates/imedge-adapter-php-mysql/tests/streams.rs`:
  `a_create_of_a_row_that_exists_keeps_its_values_and_the_stream_flows_on`,
  `a_clear_of_the_operator_during_a_batch_is_kept_and_read_by_it`,
  `an_entry_of_a_record_type_without_a_table_stops_its_nodes_stream_alone`,
  `the_foreign_keys_among_the_tables_of_rrd_files_hold`,
  `a_server_that_may_lose_a_commit_is_refused_naming_each_setting`;
- `crates/imedge-app/src/hub_link.rs`:
  `a_dropped_node_is_refused_as_unknown_until_the_inventory_knows_it_again`;
- `crates/imedge-hub/src/config.rs`: `the_store_is_the_hubs_own_by_default`,
  `a_port_or_a_ca_the_hub_would_not_use_is_refused`,
  `a_message_names_the_database_by_its_socket_or_its_host_and_port`;
- `crates/imedge-hub/tests/compare.rs`:
  `two_hubs_in_mysql_mode_fed_the_same_stream_differ_in_nothing_but_a_planted_change`;
- `crates/imedge-hub/tests/import.rs`:
  `the_import_command_takes_a_database_a_rust_hub_in_mysql_mode_wrote`;
- `crates/imedge-hub/tests/import_without_mysql.rs`:
  `a_build_without_the_mysql_mode_refuses_the_import_naming_the_feature`;
- `crates/imedge-hub/tests/local_socket.rs`:
  `a_stored_target_reaches_its_edge_node_within_5_seconds_of_the_ship_call`;
- `crates/imedge-hub/tests/mysql.rs`: `the_hub_runs_on_versions_14_and_15_and_leaves_the_schema`,
  `a_database_at_another_version_is_refused_and_named`,
  `an_edge_node_registers_in_the_php_hubs_table_of_nodes`,
  `a_hub_whose_name_another_node_holds_refuses_to_start`,
  `a_hub_that_lost_the_lock_stops_naming_the_other_hub`,
  `stopped_and_stale_records_are_removed_and_the_hub_starts`;
- `crates/imedge-hub/tests/mysql_configuration.rs`:
  `each_node_of_the_database_receives_its_own_and_a_change_within_the_period`,
  `a_node_deleted_while_linked_is_dropped_and_refused_as_unknown`,
  `the_edge_nodes_poll_their_targets_from_the_database_and_keep_no_secret`,
  `the_wait_for_a_target_passes_over_a_stall_of_the_agent`;
- `crates/imedge-hub/tests/mysql_streams.rs`:
  `the_hub_in_mysql_mode_continues_each_stream_at_its_stored_position_after_a_kill`,
  `the_hub_in_sqlite_mode_and_in_mysql_mode_hold_the_same_records`,
  `an_entry_without_a_table_stops_its_nodes_stream_until_the_operator_clears_it`,
  `a_server_that_may_lose_a_commit_keeps_the_hub_from_starting`;
- `crates/imedge-hub/tests/switch.rs`:
  `the_switch_refuses_and_changes_nothing_where_it_cannot_stop_the_php_hub_or_another_hub_writes`,
  `a_failure_after_the_shadow_hub_stopped_undoes_the_switch_and_starts_both_hubs_again`,
  `a_php_hub_that_runs_again_before_the_hub_takes_its_database_stops_the_switch_in_mysql_mode`,
  `the_hubs_program_splits_an_all_in_one_php_node_into_two_configurations_that_switch_and_start`;
- `crates/imedge-node/tests/architecture.rs`:
  `the_php_schema_and_the_mysql_adapter_are_used_as_the_adr_says`.

No test decides clause 10. The plan of the module's move names the release that drops the MySQL
mode, and the review of that plan checks it.
