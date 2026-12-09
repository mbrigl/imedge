# Ticket: The migration of an edge node reads dsMap as the PHP node writes it

## What to build

In the hash `metrics:ci` of a PHP metric store, `dsNames` names the data sources of a file in the
order of the file, and `dsMap` maps a label to its data source where the two differ, such as
`{"Memory in Byte": "Memory_in_Byte"}` or `{"ifHCOutBroadcastPkts": "ifHCOutBroadcastPkt"}`
(`schema/php-hub/metrics-feature.md`, *Files and data sources*; `aliases` of
`bench/icinga_golden.py` reads it so). `php_file` of `crates/imedge-adapter-php-hub/src/php_node.rs`
reads it the other way round: it reads `dsNames` as labels, looks each up as a key of `dsMap`, and
refuses a file whose `dsMap` names a key that is not in `dsNames`. So `imedge migrate-php` refuses
every store that holds one file of a label longer than 19 characters or with a character other
than a letter, a digit, or `_`; the interface counters `ifHCOutBroadcastPkts` and
`ifHCOutMulticastPkts` are such labels. The unit test
`an_entry_of_the_map_becomes_a_file_with_its_data_sources_in_order` holds a `dsMap` of the wrong
direction and pins the defect.

After this ticket, the migration reads each data source of `dsNames` as the name in the file, and
the label of its values as the key of `dsMap` whose value is that name, else the name itself. It
refuses a `dsMap` whose value names no data source of `dsNames`, naming it.

Verified at 4202ab3f: the only reader of `php_file` is the migration of an edge node
(`crates/imedge-node/src/migrate_php.rs`). The backlog entry also named the hub's import of a PHP
hub's Icinga files. That import reads the data sources from the tables of the central database
(`rrd_datasource_list_checksum` in `crates/imedge-adapter-php-mysql/src/import/records.rs`), not
from the hash, so it is out of scope.

## Acceptance criteria

- [ ] Given an entry whose `dsNames` is `["Memory_in_Byte", "swap_used"]` and whose `dsMap` is
      `{"Memory in Byte": "Memory_in_Byte", "swap used": "swap_used"}`, when the migration reads
      it, then the file's data sources are `Memory_in_Byte` holding `Memory in Byte` and
      `swap_used` holding `swap used`, in that order.
- [ ] Given an entry whose `dsNames` is `["ifInOctets", "ifHCOutBroadcastPkt"]` and whose `dsMap`
      is `{"ifHCOutBroadcastPkts": "ifHCOutBroadcastPkt"}`, when the migration reads it, then
      `ifInOctets` holds `ifInOctets` and `ifHCOutBroadcastPkt` holds `ifHCOutBroadcastPkts`.
- [ ] Given a `dsMap` that is empty, `[]`, or absent, when the migration reads the entry, then each
      data source holds the values of its own name.
- [ ] Given a `dsMap` whose value names no data source of `dsNames`, or whose value is no string,
      when the migration reads the entry, then it refuses the store and names the entry and the
      label.
- [ ] Given a PHP metric store with a file of a renamed data source, when `imedge migrate-php`
      runs in the migration test, then the migration succeeds and the migrated file keeps its
      values under the label.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/php_node.rs`,
  `crates/imedge-adapter-php-hub/tests/php_node.rs`, `crates/imedge-node/tests/migrate_php.rs`.
- `schema/php-hub/metrics-feature.md`, *Files and data sources*; `aliases` and `capture` of
  `bench/icinga_golden.py`.
- How `crates/imedge-node/src/migrate_php.rs` uses the pairs of `PhpFile::data_sources`.
- [OPS-edges-switch-one-by-one](../../adr/OPS-edges-switch-one-by-one.md) and
  [ARC-php-schema-in-shared-crate](../../adr/ARC-php-schema-in-shared-crate.md), *Decision*.
- Seam: the unit tests of `php_file`, and the migration test with its store of the PHP node.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Tests decide every criterion: the unit tests of `php_file` and the migration test.
- The scope is one function and its tests; a wrong result costs one revert.
- It touches data migration, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)). It fits under
  the cap of [OPS-claude-code-human-merges §6](../../adr/OPS-claude-code-human-merges.md).
- A wrong result shows as a migration test that fails or a store the migration refuses; the revert
  undoes it.
- Stop: when the PHP source at the commits of `docs/reference/README.md`, the schema description,
  and the golden capture disagree on the direction of `dsMap`, the session hands off with the
  three readings instead of choosing one.
