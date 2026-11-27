# The node's own hubs are copied into four places and their class checked again

**Observed.** The composition root hands the node's own hubs, the peers of `[mesh.peers]`, to
`Methods::with_own_hubs`, and copies of them stand in `TargetMethods.hubs`,
`CompatNamespace.hubs`, and the stream methods. Each copy is a snapshot taken when the mesh is
served. `TargetMethods::call_from` and `CompatNamespace::answer` check the class `OwnHubs` again
after `Methods::dispatch` has checked it. The checks agree while the copies do; a change to the
own hubs at run time, or to one copy, would let them differ. Found by the whole-branch security
review of 2026-11-27 (lesser 5).

**Where.** `crates/imedge-adapter-php-hub/src/link.rs` (`Methods`),
`crates/imedge-adapter-php-hub/src/targets.rs` (`TargetMethods`),
`crates/imedge-adapter-php-hub/src/stream.rs`, and `crates/imedge-node/src/peer_links.rs`
(`CompatNamespace`).
