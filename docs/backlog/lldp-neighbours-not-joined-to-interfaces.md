# The neighbours of LLDP are not joined to interfaces

**Observed.** Ticket 29 keys `lldp_neighbour` records by the local port of lldpRemTable, which is
lldpRemLocalPortNum, an LldpPortNumber of LLDP-MIB, not an ifIndex. On a bridge the MIB makes it
the bridge port (dot1dBasePort), elsewhere the ifIndex. The scenario does not read
lldpLocPortTable, which describes each local port by its own identifier and description, nor
dot1dBasePortTable of BRIDGE-MIB, which maps a bridge port to its ifIndex. An operator therefore
sees a port number, not the interface the neighbour is attached to, and on a bridge that number
can differ from the interface's ifIndex.

**Where.** `scenarios/lldp-neighbours.toml`; a join of lldpLocPortTable, or of
dot1dBasePortTable where the agent is a bridge, as the joins of ticket 25 do.
