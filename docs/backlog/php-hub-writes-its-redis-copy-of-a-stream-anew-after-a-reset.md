# The PHP hub writes its Redis copy of a node's stream anew when the node's row starts again

**Observed.** `crates/imedge-contract-tests/shadow-hub.py`, ticket 21 of the hub: one Rust edge
node, linked to the PHP hub of `php-mesh.py` and to a Rust hub in MySQL mode on a copy of the PHP
hub's database. The runs started one after another on one `php-mesh.py`. Each run deleted the
node's `datanode` row and its targets' rows, and inserted the row again at `0-0`. The PHP hub
then held rows the Rust hub did not, at the same stored position of the node's stream. There were
79 at first, 7 after four minutes, and none after eight and a half.

**Cause.** The PHP hub's peer link copies a node's stream into the PHP hub's Redis, as the stream
`db-stream-<node>`. It reads on from the last entry that copy holds (`pollRemoteStream` of
`ConnectionSubscriber`, started from `XINFO STREAM … last-entry`). The PHP hub's `DbStreamWriter`
writes the database from that copy, from the position `datanode` stores, in one transaction with
the position (`inventory-feature@5701d2b`). The script removed the database rows but not the Redis
copy. So the PHP hub wrote the previous run's entries, all above `0-0`, into its database again at
once: the rows of polls the new node had not made yet. The Rust hub reads the node alone and got
those rows only as the new node wrote them again; physical entities come every 900 s.

**Evidence** (2026-12-06, the hand-off of ticket 21's rework):

- **Run 2.** The Redis copy held the 4 entries of an aborted run. There were no differences in 60
  comparisons, 20 s apart, and the positions were equal throughout. The comparison of before the
  rework, run beside the new one on the same state, also found none.
- **Run 3.** The Redis copy held run 2's 124 entries, and the script deleted it before it
  started. 29 of 30 comparisons stood at equal positions with no difference. The one at different
  positions showed 5 rows, which the next comparison no longer showed.
- **Run 5.** This used the script without that deletion, right after run 4, so the Redis copy
  held run 4's 86 entries (07:46:39 to 07:47:58). 30 s after the node started, both hubs stood at
  the same position, `1796543416014-4`. The PHP hub held 30 rows the Rust hub lacked: 19
  `rrd_file`, 5 `snmp_interface_status`, 4 `inventory_physical_entity_sensor`, and 2
  `inventory_entity_ifmap`. 10 were left from 07:50:41 to 07:52:43, at positions that did not
  change for two minutes, and none were left from 07:53:03 on.
- **The Rust hub.** It writes a node's rows and position in one transaction (`streams::write` of
  `imedge-adapter-php-mysql` and of `imedge-adapter-sqlite`), so its stored position never runs
  ahead of its rows.

**Consequence.** The script now deletes the node's Redis copy with the rows of an earlier run. A
production PHP hub hits the same case when an operator deletes a node's `datanode` row, or sets
its position back, while the hub's Redis keeps the node's stream. The PHP hub then writes old
entries again, and in shadow operation they show as differences until the node writes the rows
again.

**Where.** The human decides whether the runbook of the shadow operation should warn against
that, or tell the operator to delete `db-stream-<node>` from the PHP hub's Redis with the row.
