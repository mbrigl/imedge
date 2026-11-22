# Three SNMP scenarios are left out until their source is settled

**Observed.** Ticket 10 translated 25 of the 30 SNMP scenarios of the PHP node into data. Neither
a public MIB nor the PHP node's output settled the other five, and the PHP node runs none of them.
Ticket 25 wrote BGP4v2 and Cisco VRF from the public MIBs of each vendor instead. The PHP node
offers neither of those two classes through `snmp.scenario` or `snmp.getScenarioDefinitions`, so
no request of them was observed. Three remain:

- `icomBsTsConfig`, `icomBsTsStatus`, `icomSensors`: they read a vendor MIB of Icom that is not
  public.

Once `docs/reference/README.md` records a licence of `snmp-feature`, the PHP classes and
`scenarios.json` settle them; otherwise a device or a MIB the maintainer names does.

**Where.** `scenarios/`, `crates/imedge-domain/tests/mib_scenarios.rs`.
