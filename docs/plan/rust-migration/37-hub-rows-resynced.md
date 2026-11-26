# Ticket: Resync the hub's rows of a node after a switch or a trimmed stream

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

Two backlog entries leave stale or missing rows at the PHP hub, and the maintainer asked on
2026-11-26 to finish what step 1 needs:

- `docs/backlog/switched-node-leaves-php-rows-until-they-change.md`: after `imedge migrate-php`
  the hub keeps the PHP node's rows until they change, and never loses rows the Rust node does
  not yield. The entry sketches the fix: read the PHP node's tables from its Redis dump by table,
  key, and checksum, turn the Rust node's first create of such a key into an update where the
  checksum differs, and delete the keys the first complete poll of a target did not yield.
- `docs/backlog/trimmed-stream-loses-referenced-definitions.md`: the shared RRD definitions are
  written once and are the first to fall out of the stream's window, so a hub that reads the
  stream from its start gets files without their definitions and stops reading the node.

Both belong to the comparison the PHP-hub adapter owns (ARC-php-hub-rows-in-adapter): what the
hub holds of a node against what the node holds now. The session decides, and records in the
hand-off, whether one mechanism serves both, for example re-emitting every entry a trimmed or
foreign position no longer covers.

## Acceptance criteria

- [ ] Given a PHP node switched by `imedge migrate-php` whose device changed before the Rust
      node's first poll, when the Rust node polls, then the hub's row holds the new value.
- [ ] Given a row the PHP node wrote and the Rust node's first complete poll of that target does
      not yield, when that poll ends, then the hub's row is deleted; a target that was not
      completely polled deletes nothing.
- [ ] Given a stream whose definitions were trimmed, when a hub reads it from its start, then it
      receives every definition its files name before those files, and sets no
      `db_stream_error`.
- [ ] Given the live harness of ticket 21 (`switch-edge.py`), when it runs again, then its checks
      pass and the comparison of `imedge-shadow-compare` reports no stale row.
- [ ] Given the two backlog entries, when the ticket closes, then each is deleted.

## Read first

- Touches: `crates/imedge-adapter-php-hub/`, `crates/imedge-adapter-store/`,
  `crates/imedge-app/`, `crates/imedge-node/src/migrate_php.rs`, `docs/backlog/`, `README.md`
- The two backlog entries; the hand-offs of tickets 11, 21 and 31 under `.scratch/`.
- [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md)

## Blocked by

- docs/plan/rust-migration/36-edge-node-hardening.md

## Mode

unattended; asked for by the maintainer on 2026-11-26.
