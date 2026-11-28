# A call passed on along a route is checked against the last relay, not its origin

**Observed.** A peer link knows only the certificate of its direct peer. A request whose `target`
names a node beyond arrives at that node from the last relay, so the node checks the roles of the
relay's certificate, not those of the node that made the call. The PHP nodes route the same way
and check nothing. Since 2026-11-22 a node passes on only the requests of a peer with the peer
role, so a peer without a role reaches no node beyond. A relay with the admin role still lends it
to any caller with the peer role that reaches it, once certificates carry roles. Step 2 needs the
call authorised at its origin.

**Where.** `crates/imedge-adapter-php-hub/src/link.rs` (`Mesh::pass_on`, `Methods::dispatch`).

**The methods of the node's own hubs.** The same holds for the methods of the class
`Access::OwnHubs`, which the adapters declare and `crates/imedge-node/src/peer_links.rs` enforces
for the compat RPC, and for the hub's `snmp.setCredentials` and `snmp.setKnownTargets`: a call that
another peer of the PHP hub sends through the hub arrives from the hub, one of `[mesh.peers]`, and
passes. Through the hub, any of its peers can thus start a discovery job, hand the node a target,
or ask a walk or a scenario of one, each of which sends a credential the node holds (found in the
reviews of ticket 12, 2026-11-25). Since ticket 05 of the mesh-hardening plan, the networks of
`[snmp] allowed-networks` limit what such a call can reach: the node sends a stored credential
only to an address inside them, refuses a seed, a walk, or a scenario outside, and holds a target
outside without polling it. Within those networks, and on a node that names none, whoever reaches
the hub still has the node send any of its credentials to an address of its choice. Step 2 needs
these calls authorised at their origin as well.
