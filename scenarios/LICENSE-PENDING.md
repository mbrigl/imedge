# LICENSE-PENDING

The scenario definitions in this directory are written from the public MIBs each names, not from
the scenario files of the PHP node. Two parts rest on running the PHP node:

LICENSE-PENDING(im-edge/tcp-feature@c069774): interface — `tcp.toml`: the connect timeout and the
retries of the PHP `tcp.check`, rebuilt from running it.

LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — `system-info.toml`,
`interface-config.toml`, `interface-status.toml`, `interface-traffic.toml`,
`interface-packets.toml`, `interface-errors.toml`, `physical-entities.toml`,
`entity-interfaces.toml`, and `entity-sensors.toml`: the objects each reads, the names, instances,
and types of their metrics, their intervals, and where the MIB leaves the behaviour open, as the
PHP node showed them on the recorded walks of `crates/imedge-domain/tests/golden/walks/`. Those
are: the bridge port number taken as the ifIndex, the last alias of an entity counting, an octet
outside UTF-8 in text read as `?`, and an ifPhysAddress of another length than six octets left
out.

The other scenarios rest on their MIB alone; the PHP node does not run them.
