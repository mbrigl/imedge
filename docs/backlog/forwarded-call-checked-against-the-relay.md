# A call passed on along a route is checked against the last relay, not its origin

**Observed.** A peer link knows only the certificate of its direct peer. A request whose `target`
names a node beyond arrives at that node from the last relay, so the node checks the roles of the
relay's certificate, not those of the node that made the call. The PHP nodes route the same way
and check nothing. Since 2026-11-22 a node passes on only the requests of a peer with the peer
role, so a peer without a role reaches no node beyond. A relay with the admin role still lends it
to any caller with the peer role that reaches it, once certificates carry roles. Step 2 needs the
call authorised at its origin.

**Where.** `crates/imedge-adapter-php-hub/src/link.rs` (`Mesh::pass_on`, `Methods::dispatch`).

**The methods of the node's own hubs.** The same holds for the methods of
the class `Access::OwnHubs`, which the adapters declare and `crates/imedge-node/src/peer_links.rs`
enforces for the compat RPC, and for the hub's `snmp.setCredentials` and
`snmp.setKnownTargets`: a call that another peer of the PHP hub sends through the hub arrives
from the hub, one of `[mesh.peers]`, and passes. Since ticket 12 these methods include
`snmp.scanRanges`, `snmp.triggerScenario`, `snmp.stopDiscoveryJob`, and
`snmp.deleteDiscoveryJobResults`. Through the hub, any of its peers can thus start a discovery job,
which sends the community of a credential the node holds, or the user name of an SNMPv3 one, to
every address of a range the caller chooses. It can equally call `snmp.setKnownTargets` with a
target at its own address and the UUID of a credential the node holds, and then wait for the
schedule or call `snmp.scenario` or `snmp.walk`, which ask that target with that credential. The
limit thus covers every path by which the node sends a stored credential: whoever reaches the hub
can have the node send any of its credentials to an address of its choice (found in the reviews of
ticket 12, 2026-11-25; the dispatcher kept it as the known limit of step 1).
