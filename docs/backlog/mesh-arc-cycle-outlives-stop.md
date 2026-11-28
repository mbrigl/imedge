# The peer links hold the node's adapters past its stop

**Observed.** With peer links, an Arc cycle runs Mesh → Methods → CompatRpc → NodeManagement →
MeshPeerLinks → Mesh. It keeps the state store (redb), the `ChangeStream`, the metric file
records, and the metric stores alive after `composition::run` returns, so no `Drop` of theirs
runs before the process exits. Ticket 36 stopped the metric stores' rrdcached explicitly for this
reason; any later cleanup that relies on `Drop`, such as a flush or a lock file removed on drop,
would not run, without a sign.

**Where.** `crates/imedge-node/src/composition.rs` (`run`, `serve_links`),
`crates/imedge-node/src/peer_links.rs`, `crates/imedge-adapter-php-hub/src/link.rs` (`Shared`,
`MeshPeerLinks`).

**Why it matters.** redb commits each write transaction, so nothing is lost today; a `Drop`
that matters added later would silently be skipped on every stop of a node with peer links.
