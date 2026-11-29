# The spanning tree state lands on the ifIndex of the bridge port number

**Observed.** BRIDGE-MIB (RFC 4188) indexes `dot1dStpPortTable` by the bridge port number and maps
it to an interface through `dot1dBasePortIfIndex`. The PHP node reads no `dot1dBasePortTable` and
takes the port number as the ifIndex: on the recorded walk `router.snmprec`, ports 7 and 100,
which are no interfaces, became rows of `snmp_interface_status` with only the STP columns, and
the interfaces got none. The scenario `interface-status` does the same, so that the golden files
match. On a device whose port numbers differ from its ifIndex values, both nodes write the STP
state to the wrong interface.

**Where.** `scenarios/interface-status.toml`. The joins of ticket 25 can express the fix as data:
the STP columns move into a `[[joins]]` table indexed by the bridge port, which also reads
`dot1dBasePortIfIndex` (1.3.6.1.2.1.17.1.4.1.2) into a field, with `on = "if_index"` and `with`
naming that field (`Join` stands in `crates/imedge-domain/src/scenario.rs`, and the mapping in
`crates/imedge-domain/src/scenario/mapping.rs` matches its `with` against any field of the joined
row). What the fix needs now is a decision, not code: the scenario's output
then departs from the PHP node's, so the golden change stream entries of the PHP-hub adapter
(`crates/imedge-adapter-php-hub/tests/golden/router.entries.json` and those of `switch`) change,
the parity with the PHP node no longer holds there, and the hub sees the STP state move to other
rows when an edge node switches.
