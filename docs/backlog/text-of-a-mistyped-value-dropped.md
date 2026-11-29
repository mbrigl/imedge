# A text field whose device answers a number is left empty, where the PHP node writes its digits

**Observed.** The sample device of `php-mesh.py` (`bench/sampledata.py`) answers
entPhySensorUnitsDisplay with an INTEGER, 60, where ENTITY-SENSOR-MIB defines a
SnmpAdminString. The PHP node writes the hub's `sensor_units_display` as the text `60`. The Rust
scenario `entity-sensors` takes the column through the conversion `text`, which takes octets
only, so the Rust node writes null. Ticket 37's live run of `switch-edge.py --change` found it:
before, the hub kept the PHP node's row after a switch, which hid the difference.

**Where.** The conversion `text` of `crates/imedge-domain/src/scenario/mapping.rs` and the field
`units_display` of `scenarios/entity-sensors.toml`. A fix would write the decimal text of a number
for a text field, as the PHP node casts it; any other text field of a mistyped value behaves the
same.

**Why it matters.** A device that types a text object as a number shows an empty column at the hub
under a Rust node where a PHP node showed its value. `switch-edge.py` leaves this column out of its
check of stale rows until it is fixed.
