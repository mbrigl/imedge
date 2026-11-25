# A switched edge node leaves the PHP node's rows at the hub until they change

**Observed.** `imedge migrate-php` (ticket 21) starts the change stream of the Rust node above the
last position of the PHP node, and it takes over the PHP node's RRD files with their records.
It does not take over the PHP node's inventory records, which the PHP node keeps in Redis in the
form of the hub's rows. The Rust node therefore starts with an empty state store:

- Its first poll of a target creates every record. For a row the hub holds already, the PHP hub
  logs the insert as `Ignoring duplicate key` and keeps the PHP node's row
  (`DbStreamWriter::processResultRow`). Where the device changed between the PHP node's last poll
  and the Rust node's first, the hub shows the PHP node's value until the record next changes and
  the Rust node sends an update.
- A row the PHP node wrote and the Rust node never yields stays at the hub, since the Rust node
  sends no delete of a record it never held: an interface that is gone, or a table of a scenario
  the PHP node polled and the Rust node's device profile does not.

No row is lost. The ticket allowed this path ("starts its change stream above the last position
the hub stored for it, or starts a full comparison by checksums"); the second path was not built.

**Where.** A fix would take the PHP node's tables from its Redis dump (`php_node` in
`crates/imedge-adapter-php-hub/`) as the hub holds them, by table, key, and checksum, and have
`node.streamDbChanges` turn the Rust node's first create of such a key into an update where the
checksum differs, and delete the keys the first complete poll of a target did not yield. The
records of the state store hold no hub rows, so that comparison belongs in the PHP-hub adapter
(ARC-php-hub-rows-in-adapter).
