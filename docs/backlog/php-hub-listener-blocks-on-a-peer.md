# The PHP hub's listener blocks on a stalling peer and ends on one that closes early

**Observed.** The PHP hub's listener runs the TLS handshake and waits for the answer to
`node.getDirectlyConnectedNodes` in the path that accepts connections, without a timeout
(`schema/php-hub/mesh-protocol.md`). A peer that stalls blocks every other peer; one that closes
before it answers ends the listener until the hub listens again. A Rust node that refuses the
hub's certificate in its handshake, such as with the transition mode off or the wrong hub UUID in
`[mesh.peers]`, closes early in just this way. The Rust node answers the routing message at once
while it waits for its own, but cannot keep a misconfigured link from ending the hub's listener.

**Where.** The PHP node's `RpcConnections` (upstream), `crates/imedge-adapter-php-hub/src/link.rs`.
