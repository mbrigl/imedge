# The node refuses an rrdtool command that writes a file or names a daemon, unlike the PHP node

**Observed.** `rrd.graph` and `rrd.data` take a whole rrdtool command. The PHP node runs it as it
comes: `graphv /dev/null …` has rrdtool write the image into the named file, then fails to read the
graph info, and `--daemon` or `daemon=` in a `DEF` reaches any rrdcached. Any peer of the PHP hub's
CA could so overwrite a file the node can write, such as its configuration, its key, or `ca.pem`.
Since the review of the ticket for Icinga Web 2 at the PHP hub (2026-11-24) the Rust node writes
`graph` and `graphv` to standard output (`-`) alone and refuses every word that names a daemon, on
the local socket and over a link. This is a deliberate deviation from the PHP node. Icinga Web 2 and
every recorded case write to `-`. They name no daemon but an empty one: the data sources view asks
for its previews with `--daemon ''`, which reads without rrdcached. The node drops an empty
`--daemon` and has the store's own rrdcached serve the command (ticket 32; the case `rrd.graph: an
SVG read without rrdcached, as the previews of a file's data sources ask`). The case `rrd.graph: a
graph into a file is refused` records it with `deviation`. Since the whole-branch review of
2026-11-27 the check reads the words as rrdtool's pipe mode splits them: at a blank alone, with
quotes of either kind, and without escapes, so a word that a tab or a quote holds together, such as
`\t-`, is judged whole. The node passes those words to rrdtool as its arguments, so rrdtool runs the
words the check judged, whatever its version. `rrd.calculate` builds its command itself, with each
name quoted and `:` escaped, so it writes to `/dev/null` and reaches the store's own rrdcached
alone. It still reads any RRD file a `DEF` names by a path outside the data directory.

**Where.** `confined` in `crates/imedge-adapter-rrd/src/store.rs`, and
`crates/imedge-contract-tests/cases/rrd.graph.json`.
