# The answers of snmp.scenario have no byte bound

**Observed.** The answer of `snmp.scenario` is the only answer of the compat RPC left without a
bound in bytes. A table scenario walks each of its columns up to `WALK_MOST`, 10,000 rows, and
the answer holds every binding of every column. A peer that holds a node certificate may call
the method (`Access::PeerRole`). It may name a table scenario such as `interface-config`
(`scenarios/interface-config.toml`) on an address inside the allowed networks, where a switch
with 10,000 interfaces answers, or an agent of its own. Where ifName, ifAlias, and ifDescr hold
255 control bytes each, 6 bytes of JSON per byte, these three columns alone take about 46 MB.
Longer columns take the answer past 64 MiB, which ends the link it would cross at
`FRAME_AT_MOST` or `QUEUED_AT_MOST`, and `imedge rpc` at `ANSWER_AT_MOST`. Found by the review
of ticket 16 of revision-2026-11-28 (finding 2).

**Why not now.** The maintainer decided on 2026-11-29 to keep it out of ticket 16. A page of
`snmp.walk` may end early because its client goes on with `nextOid`. The PHP protocol gives
`snmp.scenario` no continuation, so a cut answer would lose rows of the table without a sign to
its client. A bound needs a design of its own: what a cut answer says, or how the client asks for
the rest.

**Where.** `crates/imedge-adapter-compat/src/snmp.rs` (`snmp.scenario`, `response`) and
`crates/imedge-app/src/snmp_management.rs` (`SnmpManagement::run`, `WALK_MOST`).
