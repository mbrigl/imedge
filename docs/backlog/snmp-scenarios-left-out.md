# Five SNMP scenarios are left out until their source is settled

**Observed.** Ticket 10 translated 25 of the 30 SNMP scenarios of the PHP node into data. Neither
a public MIB nor the PHP node's output settles the other five, and the PHP node runs none of them:

- BGP4v2: draft-ietf-idr-bgp4-mibv2 never got an OID, and the vendor copies differ (Arista under
  enterprise 30065 with the layout of draft 13, Juniper `jnxBgpM2` with the layout of drafts 2 and
  3, Cisco `cbgpPeer2Table` of CISCO-BGP4-MIB). Which of them the PHP class reads is unknown.
- Cisco VRF: CISCO-VRF-MIB (`cvVrfTable`) and MPLS-L3VPN-STD-MIB (RFC 4382,
  `mplsL3VpnVrfTable`) both describe VRFs; which one the PHP class reads is unknown.
- `icomBsTsConfig`, `icomBsTsStatus`, `icomSensors`: they read a vendor MIB of Icom that is not
  public.

Once `docs/reference/README.md` records a licence of `snmp-feature`, the PHP classes and
`scenarios.json` settle them; otherwise a device or a MIB the maintainer names does.

**Where.** `scenarios/`, `crates/imedge-domain/tests/mib_scenarios.rs`.
