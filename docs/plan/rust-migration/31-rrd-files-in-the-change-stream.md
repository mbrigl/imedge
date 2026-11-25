# Ticket: Report a Rust edge node's RRD files to the PHP hub through the change stream

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

The PHP node's metric store adds a set of entries to its change stream for each RRD file it creates
(`metrics-feature`, `DeferredRedisTables::processDeferredMeasurement`), and removes the file's
entry when the file is deleted (`SingleStoreApi`). The entries go to five tables of the PHP hub:
`rrd_archive_set`, `rrd_archive`, `rrd_datasource_list`, `rrd_datasource`, and `rrd_file`.
Icinga Web 2 finds a device's graphs through these rows.

The Rust metric store of ticket 13 keeps the same facts in its own inventory
(`imedge-rrd-inventory.jsonl`), but it writes nothing into the change stream of ticket 11. So a
PHP hub learns of no file a Rust node creates
(`docs/backlog/rrd-files-not-in-the-change-stream.md`).
On 2026-11-25 the maintainer decided this is a step-1 ticket, to land before the shadow operation
of ticket 21.

The session closes the gap in these parts:

- **Generic records:** the metric store reports each file to the state store as records of its
  own, in the domain's words and not in PHP's column names:
  - the file, with its measured instance, tags, step, and file facts;
  - its data source list and data sources, in file order, each with its name and alias;
  - its archive set and archives.

  It does so through the application port `StateStore`. The metric store adapter does not depend
  on the store adapter; the composition root wires them. A file deleted through `rrd.*` or
  `metricStore.*` deletes its record.
- **Files that already exist:** the files in the inventory that have no record yet, such as files
  created before this ticket, are reported once when the node starts.
- **Identity:** a file is reported only for a target the hub knows by its UUID, like the other
  records of ticket 11 (`ChangeStream::identifying`). The records of every other target stay in the
  local store.
- **Translation in the PHP-hub adapter:** the translation writes the five tables of the PHP hub as
  the PHP node fills them:
  - The UUIDs of the archive set and the data source list are UUIDv5 under the namespace
    `2e012390-58f9-4e84-8d15-ac61fec61ff1` over the definition's text. This makes them equal to a
    PHP node's for the same definition, so nodes share these rows.
  - `device_uuid` is the target's UUID.
  - `metric_store_uuid` is the store's UUID.
  - The data sources are numbered from 1.
  - `tags` is JSON text.
- **One producer per hub table:** the record types of RRD files have exactly one producer, the
  metric store. The structural test `tests/producers.rs` of the PHP-hub adapter, which so far
  knows only scenarios, admits the metric store as a producer. It still holds that no hub table
  has two producers.

## Acceptance criteria

- [ ] Given a Rust node whose metric store creates a file for an identified target, when the hub
      reads its change stream, then the stream carries the five tables' entries for it. Given the
      file is deleted, then it carries the delete of the `rrd_file` entry.
- [ ] Given the same `RraSet` and `DsList` definitions, when the PHP node's golden UUIDs are
      compared with the translation's, then they are equal. The golden is taken from the PHP code
      under `.scratch/bench-02/php/` and checked in as test data of the PHP-hub adapter.
- [ ] Given a node with files in its inventory and no records for them, when it starts, then it
      reports each file once, and a second start reports none.
- [ ] Given a file of a target without a hub UUID, when the stream is read, then it carries no
      entry for the file.
- [ ] Given the PHP mesh with MariaDB and the walks of `hub-rows.py`, when a Rust node and a PHP
      node measure the same targets, then the hub's five tables hold the same rows for both. The
      exceptions are the file's UUID and filename, which the PHP node draws at random and the Rust
      node derives. A graph request through the hub for a Rust node's file reaches that node.
- [ ] Given `crates/imedge-node/tests/architecture.rs`, when this ticket is done, then no adapter
      depends on another, and no PHP-hub name appears outside the PHP-hub adapter.

## Read first

- Touches: `crates/imedge-domain/`, `crates/imedge-app/`, `crates/imedge-adapter-rrd/`,
  `crates/imedge-adapter-store/`, `crates/imedge-adapter-php-hub/`, `crates/imedge-node/`,
  `crates/imedge-contract-tests/`
- The hand-offs of tickets 13 and 11: `.scratch/rust-migration-13-metric-store.md` and
  `.scratch/rust-migration-11-state-store-and-stream.md`.
- The PHP producer, under `.scratch/bench-02/php/metrics-feature/src/`:
  `FileInventory/DeferredRedisTables.php` and `Api/StoreApi/SingleStoreApi.php`.
- `docs/backlog/rrd-files-not-in-the-change-stream.md`. This ticket deletes it.
- [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md),
  [ARC-hexagonal-ports-adapters](../../adr/ARC-hexagonal-ports-adapters.md).

## Blocked by

- docs/plan/rust-migration/13-metric-store.md
- docs/plan/rust-migration/11-state-store-and-stream.md

## Mode

unattended. If the PHP text of an `RraSet` or `DsList` cannot be rebuilt byte for byte from what
the Rust store knows, record the mismatch as a deviation in the hand-off and continue. A mismatch
only gives these rows UUIDs of their own. Stop and hand back if the hub refuses or drops the rows.

A file the PHP node created, and that a switched node reuses, keeps its PHP row and UUID. Ticket
21's migration brings those UUIDs into the inventory, so that the start report of this ticket
does not send a second row for them. This ticket builds nothing for that.
