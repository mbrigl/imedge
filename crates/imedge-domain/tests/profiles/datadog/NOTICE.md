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

Many values of the walks are synthetic, such as random words in octet strings, and some
sysObjectIDs are made up; their structure, the object identifiers and the shape of the indexes, is
what the test holds the scenarios to.
