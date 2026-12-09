# Ticket: The import keeps the PHP hub's own Icinga files out of the edge nodes' records

## What to build

The PHP hub's database holds the files of the PHP hub's own metric store of Icinga performance
data. No writer of the PHP hub sets `rrd_file.datanode_uuid`, so the database does not tell those
files from an edge node's. The placement of `rrd_file` rows in
`crates/imedge-adapter-php-mysql/src/import/records.rs` places a file of a store that is not among
the import's own stores by its node, else by the node of its subject, else by the store's single
node. A host whose name is a UUID is the subject of its files, so a file of a host named by a
target's UUID goes to that target's node. Every other file of that store then follows it by the
"store's single node" rule.

`imedge-hub import` (`crates/imedge-hub/src/import.rs`) passes only the Rust hub's own store as
its own. So in shadow operation in SQLite mode, the Rust hub's store holds the PHP hub's own files
as records of an edge node. No change stream of that node writes them. `imedge-hub compare` leaves
them out by `--php-store`, but other readers do not: a node's records over the REST interface, and
a hub link that ships a node's records. The test
`a_hub_in_sqlite_mode_on_the_import_fed_the_same_stream_differs_in_nothing` of
`crates/imedge-hub/tests/compare.rs` holds such a file (finding 1 of the third review of ticket 21
of the hub).

Verified at 4202ab3f: the switch is not affected. `imedge-hub switch` writes the PHP hub's store
into `[icinga] store_uuid` of the switched configuration before it imports
(`crates/imedge-hub/src/switch.rs`), so its import takes that store as the hub's own. Only the
standalone import of shadow operation places the files under an edge node.

The maintainer had these options for what the import does:

1. The import leaves the files of the PHP hub's own store out and reports them, as it reports
   other rows it leaves out. The operator names that store with `--php-store`, as for the
   comparison, or the import reads it from the `uuid` of `.icinga-metrics/metric-store.json` in a
   directory the operator names. The Rust hub in shadow operation writes its own Icinga files and
   needs none of the PHP hub's.
2. The import takes the PHP hub's own store as one of its own stores, by the same option, so that
   the files become the hub's own files, as the switch's import does.
3. The behaviour stays, and the runbook of shadow operation names it.

The maintainer chose option 1 on 2026-12-09: the import leaves the files of the PHP hub's own
store out and reports them. The session chooses between `--php-store` and reading
`metric-store.json`, and says why in the hand-off.

This ticket builds the choice, its test, and the README's *Importing a PHP hub's database*. The
comment of the comparison test that cites this ticket changes with it.

## Acceptance criteria

- [ ] Given a PHP hub's database with a file of the PHP hub's own store whose subject is a target
      of an edge node, and one whose subject is no target, when `imedge-hub import` runs in shadow
      operation, then neither file is a record of the edge node in the Rust hub's store, and the
      import reports both as left out.
- [ ] Given the same database, when `imedge-hub switch` imports it, then the result holds both
      files as the hub's own files, as before.
- [ ] Given the comparison test of shadow operation, when it runs, then it passes, and the
      comparison finds no difference.
- [ ] Given an option or a file the operator names wrongly, such as a store UUID the database does
      not hold, when the import runs, then it refuses and writes nothing, naming the store.

## Read first

- Touches: `crates/imedge-adapter-php-mysql/src/import/records.rs`,
  `crates/imedge-adapter-php-mysql/src/import/mod.rs`, `crates/imedge-hub/src/import.rs`,
  `crates/imedge-hub/src/main.rs`, `crates/imedge-hub/tests/import.rs`,
  `crates/imedge-hub/tests/compare.rs`, `README.md`.
- [DAT-central-store-own-schema §9](../../adr/DAT-central-store-own-schema.md) to
  [DAT-central-store-own-schema §12](../../adr/DAT-central-store-own-schema.md) and
  [DAT-mysql-mode-ends-with-rest §10](../../adr/DAT-mysql-mode-ends-with-rest.md); G-4 of the
  specification, its known difference of each hub's own metric store.
- The golden path: `check_store` and `--php-store` of `crates/imedge-hub/src/compare.rs`.
- Seam: the hub's import tests and comparison tests against MariaDB. A test that finds no MariaDB
  returns early; the session confirms that its tests ran.

## Blocked by

- None (can start immediately)

## Mode

unattended: the maintainer chose the placement on 2026-12-09.

- Tests decide every criterion.
- The scope is the import and its tests; a wrong result costs one revert.
- It touches data migration, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)).
- A wrong result shows as a red import or comparison test; the revert undoes it.
- Stop: when the choice would change what G-4 lists as a known difference, or the switch's import
  would change its result, the session hands off.
