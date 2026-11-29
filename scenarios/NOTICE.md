# Sources of the scenario definitions

The scenario definitions in this directory are written from the public MIBs each names, not from
the scenario files of the PHP node, except where this notice says otherwise. One part rests on
`tcp-feature`, by running the PHP node. Three parts rest on `snmp-feature`: the first on running
the PHP node, the second on reading its scenario classes and, for most of its scenarios, on running
it too, the third on reading its scenario classes alone.

Mirrors im-edge/tcp-feature@c069774: `tcp.toml`: the connect timeout and the retries of the PHP
`tcp.check`, rebuilt from running it.

Mirrors im-edge/snmp-feature@e264775: `system-info.toml`, `interface-config.toml`,
`interface-status.toml`, `interface-traffic.toml`, `interface-packets.toml`,
`interface-errors.toml`, `physical-entities.toml`, `entity-interfaces.toml`, and
`entity-sensors.toml`: the objects each reads, the names, instances, and types of their metrics,
their intervals, and where the MIB leaves the behaviour open, as the PHP node showed them on the
recorded walks of `crates/imedge-domain/tests/golden/walks/`. Those are: the bridge port number
taken as the ifIndex, the last alias of an entity counting, an octet outside UTF-8 in text read as
`?`, and an ifPhysAddress of another length than six octets left out.

Derived from im-edge/snmp-feature@e264775: the sixteen scenarios the scheduler of the PHP node
does not run, held to the PHP node by ticket 28: `bgp-peers`, `cdp-config`, `cdp-neighbours`,
`cisco-cpu`, `cisco-entity-sensors`, `filesystems`, `installed-software`, `interface-stack`,
`ip-addresses`, `ipv4-addresses`, `lm-fans`, `lm-temperatures`, `lm-voltages`,
`logical-entities`, `processes`, and `storage`. Each was compared with its PHP scenario class and
with `data/scenarios.json`, which the classes produce: the objects each reads, its index, the names
and types of its fields and metrics, its interval, and its conversions. Taken over from that
reading, in own words: the intervals of `cdp-config`, `filesystems`, `ip-addresses`, `lm-fans`,
`lm-temperatures`, `lm-voltages`, `logical-entities`, and `storage`, and cdpGlobalLastChange in
`cdp-config`. Of these, the thirteen the PHP node offers by `snmp.scenario` also rest on running
it: `crates/imedge-domain/tests/golden/` and `crates/imedge-adapter-php-hub/tests/golden/` hold
what it wrote.

Derived from im-edge/snmp-feature@e264775: `icom-bs-ts-config`, `icom-bs-ts-status`, and
`icom-sensors`, from the scenario classes `PollIcomBsTsConfig`, `PollIcomBsTsStatus`, and
`PollIcomSensors` and their entries in `data/scenarios.json`: the objects each reads, its index,
its interval, and the labels of its numbers, in own words. Icom's MIB is not public, and the PHP
node runs none of them, so nothing else holds them; `crates/imedge-domain/tests/icom/` holds the
walk they are tested on.

The other scenarios rest on their MIB alone; the PHP node does not run them.

`tcp-feature` and `snmp-feature` are under the MIT License; their copyright notice and licence
text stand in
[`THIRD-PARTY-NOTICES.md`](../THIRD-PARTY-NOTICES.md).
