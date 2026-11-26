# The domain's StreamId knows the `$` of the PHP hub's stream reads

**Observed.** Ticket 02 of the design revision of 2026-11-26 put the reading of the positions
`-`, `+`, `$`, and `<ms>[-<n>]` into one type, `StreamId` in `imedge-domain`. Only
`node.streamDbChanges`, which the PHP hub calls, takes `New` (`$`); the compat RPC refuses it.
`$` is thus wire knowledge of the PHP hub, and the type as a whole is the Redis form of a stream
position on the local socket and the peer link, not a word of the domain. It may belong in
`imedge-wire`, beside `INVALID_POSITION`. The review of ticket 02 left it in the domain for now.

**Where.** `crates/imedge-domain/src/stream.rs` (`StreamId`, `StreamPosition::from_str`), its
callers `crates/imedge-adapter-compat/src/stream.rs`, `crates/imedge-adapter-compat/src/snmp.rs`,
and `crates/imedge-adapter-php-hub/src/stream.rs`.

**Why it matters.** ARC-php-hub-rows-in-adapter keeps the domain free of what a node does only for
the PHP hub. Step 2 drops the PHP hub's stream reads, and the domain then still carries a form
that only the wire uses.
