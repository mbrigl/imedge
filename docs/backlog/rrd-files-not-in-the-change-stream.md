# The Rust metric store sends its RRD files to no change stream

**Observed.** The PHP node's metric store writes an entry per RRD file it creates into its change
stream, for the five tables of RRD files the PHP hub stores (the file, its data source list and
data sources, its archive set and archives), and Icinga Web 2 finds the graphs of a device through
those rows. The Rust metric store (ticket 13) keeps the same facts in its inventory,
`<store>/imedge-rrd-inventory.jsonl`. The node has a state store and a change stream since ticket
11, which the PHP hub reads, but the metric store writes no record into it, and the translation of
the PHP-hub adapter has no table of RRD files, so a PHP hub learns of no file a Rust node creates.

**Where.** `crates/imedge-adapter-rrd/src/inventory.rs` and `store.rs`, the port `StateStore` of
`crates/imedge-app/src/ports.rs`, and `translation.toml` of `crates/imedge-adapter-php-hub/`.
