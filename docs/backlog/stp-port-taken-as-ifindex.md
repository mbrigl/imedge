# The spanning tree state lands on the ifIndex of the bridge port number

**Observed.** BRIDGE-MIB (RFC 4188) indexes `dot1dStpPortTable` by the bridge port number and maps
it to an interface through `dot1dBasePortIfIndex`. The PHP node reads no `dot1dBasePortTable` and
takes the port number as the ifIndex: on the recorded walk `router.snmprec`, ports 7 and 100,
which are no interfaces, became rows of `snmp_interface_status` with only the STP columns, and
the interfaces got none. The scenario `interface-status` does the same, so that the golden files
match. On a device whose port numbers differ from its ifIndex values, both nodes write the STP
state to the wrong interface.

**Where.** `scenarios/interface-status.toml`; the mapping would need a join of two tables, which
`crates/imedge-domain/src/scenario.rs` does not have.
