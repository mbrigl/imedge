# A trimmed change stream can lose definitions its files still name

**Observed.** The node writes the shared RRD definitions (archive sets and data source lists)
into its change stream once and never rewrites them (ticket 31). On a node that runs for a long
time they are therefore the first entries to fall out of the stream's window of 500,000 entries
(ticket 11). The files that name them can stay inside it.

A hub that reads continuously already holds the definition rows, so nothing happens there. A hub
that reads the stream again from its start, for example with a fresh or restored database, gets
the files without their definitions. The PHP hub's `rrd_file` refers to both with RESTRICT, so it
refuses the insert, sets `db_stream_error`, and stops reading the node until an operator clears
it.

A PHP node's capped Redis stream has the same gap, and so does any record type of ticket 11 with
references. The question is how ticket 11 resyncs a hub after a trim, for example by a full
comparison by checksums, or by re-emitting what trimmed entries were still referenced.

**Where.** The trim of `crates/imedge-adapter-store/`, `ChangeStream` in `crates/imedge-app/`, and
the stream reading of `crates/imedge-adapter-php-hub/src/stream.rs`.
