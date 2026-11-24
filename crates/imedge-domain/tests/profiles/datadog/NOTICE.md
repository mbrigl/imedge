# Walks of Datadog's integrations-core

The `.snmprec` files of this directory are excerpts of the walks under
`snmp/tests/compose/data/` of
[DataDog/integrations-core](https://github.com/DataDog/integrations-core)
at commit `c6cac33b42ac12ef5f0e84008a7f008068e3bbbb`, each of the file of the same name. They are
redistributed under the BSD 3-Clause licence of that repository, whose copyright notice, conditions,
and disclaimer stand in [`LICENSE`](LICENSE) beside this file. Datadog does not endorse this
project.

Each excerpt keeps the lines of sysDescr and sysObjectID and the lines below the object identifiers
the scenarios read that `crates/imedge-domain/tests/profiles.rs` replays on it; nothing else was
changed. Those of `arista-switch.snmprec` include its rows below aristaBgp4V2Objects
(1.3.6.1.4.1.30065.4.1.1), and `huawei-routers.snmprec` keeps the rows of hwBgpPeerAddrFamilyTable,
hwBgpPeerTable, and hwBgpPeerRouteTable (below 1.3.6.1.4.1.2011.5.25.177.1.1).

The excerpts of the standard MIBs keep, besides sysDescr and sysObjectID, only these lines:

| File | Lines kept |
|---|---|
| `_generic-lldp.snmprec`, `aos-lldp.snmprec`, `cisco-cdp-lldp.snmprec` | the columns 4 to 12 of lldpRemTable of LLDP-MIB (below 1.0.8802.1.1.2.1.4.1.1) |
| `_generic-ospf.snmprec` | the columns 3 to 8 of ospfNbrTable (below 1.3.6.1.2.1.14.10.1) and the columns 3, 4, 5, 12, 13, 14, 15, 23, and 24 of ospfIfTable (below 1.3.6.1.2.1.14.7.1) of OSPF-MIB |
| `_generic-ucd.snmprec`, `_generic-ucd-base.snmprec`, `_generic-ucd-cpu-mem.snmprec` | of UCD-SNMP-MIB, the memory scalars 3, 4, 5, 6, 11, 13, 14, and 15 (below 1.3.6.1.4.1.2021.4), laLoadInt (below 1.3.6.1.4.1.2021.10.1.5), and the systemStats scalars 50 to 56, 61, and 64 to 67 (below 1.3.6.1.4.1.2021.11) |
| `arista-switch.snmprec`, `aruba-cx-switch.snmprec` | in addition, their row of ospfNbrTable (below 1.3.6.1.2.1.14.10.1) |
| `cisco-nexus.snmprec` | in addition, its rows of cempMemPoolTable of CISCO-ENHANCED-MEMPOOL-MIB (below 1.3.6.1.4.1.9.9.221.1.1.1.1) |

A file holds a line only where its walk has it. The lines are those of the walk, in its order;
nothing else was changed.

Many values of the walks are synthetic, such as random words in octet strings, and some
sysObjectIDs are made up; their structure, the object identifiers and the shape of the indexes, is
what the test holds the scenarios to.
