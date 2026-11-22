# A call passed on along a route is checked against the last relay, not its origin

**Observed.** A peer link knows only the certificate of its direct peer. A request whose `target`
names a node beyond arrives at that node from the last relay, so the node checks the roles of the
relay's certificate, not those of the node that made the call. The PHP nodes route the same way
and check nothing. Since 2026-11-22 a node passes on only the requests of a peer with the peer
role, so a peer without a role reaches no node beyond. A relay with the admin role still lends it
to any caller with the peer role that reaches it, once certificates carry roles. Step 2 needs the
call authorised at its origin.

**Where.** `crates/imedge-adapter-php-hub/src/link.rs` (`Mesh::pass_on`, `Methods::dispatch`).
