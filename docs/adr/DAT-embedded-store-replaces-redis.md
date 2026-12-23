# DAT-embedded-store-replaces-redis: An embedded store replaces Redis

- **Status:** 🟢 accepted
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** the state store, the change stream, and messaging between components

## Context

The PHP node needs Redis because PHP has no threads. Redis gives it shared state, atomic updates,
a message bus, and change streams. One Rust process needs only persistent state with a change log
([analysis, section 6](../reference/de/analyse.md)).

## Decision

We will keep inventory records and the change stream in redb and pass messages through in-process
channels.

1. The state store keeps inventory records with checksums in redb.
2. A change of records and its change stream entry are written in one transaction.
3. Components exchange messages through in-process channels.
4. The node runs no Redis instance.

**Out of scope:** the measurement path, which
[DAT-metrics-local-sensor-value-travels](DAT-metrics-local-sensor-value-travels.md) decides.

## Latitude

None.

## Alternatives considered

- **Keep Redis** — one more service, socket, and Lua scripts per node.
- **SQLite** — compiles C; redb is pure Rust.
- **fjall, sled** — fjall is younger; sled is stagnant.

## Sources / Prior art

- [redb](https://docs.rs/redb)
- [Analysis, section 6](../reference/de/analyse.md)

## Consequences

- Positive: one process, fewer moving parts.
- Negative / trade-offs: redb allows one writer; writes are batched.
- Follow-ups: none.

## Enforcement

Tests cite this ADR with `Verifies:`.

- A test aborts the process during a write and asserts that no acknowledged change is lost:
  `no_acknowledged_change_is_lost_when_the_process_is_killed` in
  `crates/imedge-adapter-store/tests/store.rs`.
- A test asserts that the node starts no Redis process:
  `the_node_reports_ready_and_stops_cleanly_on_sigterm` in `crates/imedge-node/tests/service.rs`.
- Further tests that cite this ADR, by file:
  - `crates/imedge-adapter-store/tests/store.rs`:
    `a_change_and_its_entry_are_written_together_and_read_both_ways`,
    `every_later_entry_lies_above_the_floor_which_lies_at_most_a_minute_ahead`,
    `two_scenarios_that_write_one_record_type_keep_their_records_apart`,
    `the_stream_lacks_the_entries_of_the_replaced_node_and_those_a_trim_removed`,
    `a_trim_keeps_the_entries_of_the_definitions`,
    `an_update_removes_single_records_by_type_and_key`,
    `adopted_records_write_no_entry_and_a_later_update_compares_with_them`,
    `unconfirmed_records_stay_until_they_are_confirmed_or_deleted`,
    `the_changes_of_an_update_take_positions_in_the_order_of_its_records`,
    `a_forgotten_target_loses_every_record_with_an_entry_each`,
    `acknowledgements_stay_and_a_trim_up_to_a_position_keeps_the_definitions`;
  - `crates/imedge-app/src/collect.rs`: `only_a_target_that_answered_is_polled_completely`;
  - `crates/imedge-app/src/inventory.rs`:
    `a_record_is_created_updated_and_deleted_only_when_it_changes`,
    `unconfirmed_records_go_only_after_every_scenario_polled_the_target_completely`,
    `a_target_is_polled_by_other_scenarios_only_while_its_health_scenario_reaches_it`;
  - `crates/imedge-app/src/metric_files.rs`:
    `files_of_one_layout_share_their_set_and_list_and_a_deleted_file_leaves_them`,
    `the_definitions_belong_to_the_node_and_come_before_the_files_that_name_them`;
  - `crates/imedge-app/src/snmp_collect.rs`:
    `a_context_that_does_not_answer_keeps_the_unconfirmed_records_of_the_target`;
  - `crates/imedge-node/tests/golden_stream.rs`:
    `a_sequence_of_walks_yields_the_entries_of_the_php_node`;
  - `crates/imedge-node/tests/rrd_files.rs`:
    `the_files_a_store_held_before_it_reported_them_are_reported_once`;
  - `crates/imedge-node/tests/rrd_reports.rs`:
    `a_store_whose_start_report_fails_keeps_the_others_reporting`,
    `a_file_deleted_while_it_is_reported_leaves_no_record`,
    `a_failed_report_is_made_good_by_the_next_report`;
  - `crates/imedge-node/tests/switched_rows.rs`:
    `a_switched_node_brings_the_hub_to_the_device_and_a_silent_target_keeps_its_rows`.
