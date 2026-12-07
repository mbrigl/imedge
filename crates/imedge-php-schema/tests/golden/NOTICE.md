# Change stream entries of the PHP node

Mirrors im-edge/snmp-feature@e264775: `*.entries.json` hold the change
stream entries the PHP node wrote for one target from the recorded walks of
`crates/imedge-domain/tests/golden/walks/`, captured by `bench/golden.py` with the commits and the
node and target UUIDs each file names: table, action, key, key properties, checksum, and value.
`*.on-request.entries.json` hold those it wrote from the scenarios it ran on request
(`snmp.scenario`, `bench/golden.py --on-request`), which the file names, and
`on-request.translation.toml` states their tables, columns, and encodings in the form of the
translation. `*.sequence.entries.json` hold the entries, with their positions, it wrote for the
target's health, system, and interfaces' status while it polled the walks the file names in turn,
and none for a while (`bench/golden.py --sequence`). An entry with a member `deviation` holds the
translation's form, and the PHP node's under `deviation`. No upstream file is copied.

Mirrors im-edge/metrics-feature@46e7280: `rrd-definitions.json` holds, for
three measurements, the data sources and archives of the file the PHP node's metric store creates
for it, its archive set's and data source list's text, and their UUIDv5, as
`bench/rrd_definitions_golden.php` computed them with the metrics feature's own classes and
rrdtool. No upstream file is copied.

The repositories of im-edge these files rest on are under the MIT License; their copyright notice
and licence text stand in [`THIRD-PARTY-NOTICES.md`](../../../../THIRD-PARTY-NOTICES.md).
