# The Rust metric store sends its RRD files to no change stream

**Observed.** The PHP node's metric store writes an entry per RRD file it creates into its change
stream, for the five tables of RRD files the PHP hub stores (the file, its data source list and
data sources, its archive set and archives), and Icinga Web 2 finds the graphs of a device through
those rows. The Rust metric store (ticket 13) keeps the same facts in its inventory,
`<store>/imedge-rrd-inventory.jsonl`, but no change stream exists yet, so a PHP hub learns of no
file a Rust node creates. The inventory also lives in a file of its own rather than in the state
store.

**Where.** `crates/imedge-adapter-rrd/src/inventory.rs` and `store.rs`, the state store and change
stream of ticket 11, and the translation of `crates/imedge-adapter-php-hub/`.
