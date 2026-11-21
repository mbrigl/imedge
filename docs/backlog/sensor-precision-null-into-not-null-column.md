# A sensor without entPhySensorPrecision writes null into a NOT NULL column

**Observed.** `inventory_physical_entity_sensor.sensor_precision` is declared NOT NULL
(`schema/php-hub/central-schema.md`). On the recorded walk `router.snmprec`, whose sensor lacks
`entPhySensorPrecision`, the PHP node's entry carried `"sensor_precision":null`. The hub's insert
of that row fails, and any failed entry but a duplicate stops the node's whole change stream until
an operator clears `datanode.db_stream_error`. The PHP-hub adapter writes the same entry, since the
golden file holds it. Whether the hub's MariaDB in its SQL mode refuses the null, and whether the
adapter writes the column's default (0) or withholds the record instead, is not decided.

**Where.** `crates/imedge-adapter-php-hub/src/translation.toml`, the ingest of change streams in
`inventory-feature`.
