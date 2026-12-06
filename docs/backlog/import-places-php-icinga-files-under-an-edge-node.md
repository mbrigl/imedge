# The import may place the PHP hub's own Icinga files under an edge node

**Observed.** The third review of ticket 21 of the hub, and the process test
`a_hub_in_sqlite_mode_on_the_import_fed_the_same_stream_differs_in_nothing` of
`crates/imedge-hub/tests/compare.rs`. The PHP hub's database holds two files of the PHP hub's own
metric store of Icinga performance data. One belongs to a host named by the UUID of a target of
an edge node; the other belongs to a host that is no target. `imedge-hub import` (ticket 20) runs
with the Rust hub's own store as its own. It places both files under the edge node and leaves
none of them out.

**Cause.** `crates/imedge-adapter-php-mysql/src/import/records.rs`, the placement of `rrd_file`
rows (lines 382-393 at eeb881d0), places a file by its `datanode_uuid`, else by the node of its
device, else by the store's single node:

- The PHP metrics feature makes a host name that is a UUID the subject of its files
  (`DeferredRedisTables`, `metrics-feature@46e7280`). So a file of a host named by a target's UUID
  has that target as its device, and goes to the target's node.
- Once one file of a store has a node, the "store's single node" rule places every other file of
  the store that names no node under the same node.
- No writer of the PHP hub sets `rrd_file.datanode_uuid`. The line that would is commented out,
  so the column does not tell the PHP hub's own files from an edge node's.

**Consequence.** The Rust hub's SQLite store holds the PHP hub's own Icinga files as records of an
edge node, which no change stream of that node writes. `imedge-hub compare` leaves them out by
`--php-store`. Other readers of the Rust hub's store do not leave them out. Such a reader is a
node's records over the API, or a hub link that ships a node's records.

**Where.** The maintainer decides at the pull request of ticket 21. Options:

- the import takes the PHP hub's own store as its own as well. The hub's import of ticket 20
  could take it by an option like `--php-store`, or read it from the `uuid` of
  `.icinga-metrics/metric-store.json` in the PHP hub's Icinga store directory. The database
  cannot tell it, since no column there ties a file to the hub that wrote it;
- or the behaviour stays, and the runbook names it.
