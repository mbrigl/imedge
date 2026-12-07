# The PHP mesh's peer types are held, but only tests use them

**Observed.** `PhpPeerType` and `Direction` of the PHP-hub adapter, with `PhpPeerType::of`, class
the other side of a link as a PHP node does. No code of the node calls them; only the test
`classes_peers_by_direction_and_trust` does. ARC-php-schema-in-shared-crate §3 has the adapter hold
the peer types, and the glossary entry **Peer type** has the adapter know them, so the maintainer
kept them when ticket 08 of the design revision of 2026-11-28 removed the other code that only
tests called (lesser 3 of the whole-branch security review of 2026-11-27).

**Where.** `crates/imedge-adapter-php-hub/src/mesh.rs` (`PhpPeerType`, `Direction`, the test);
`crates/imedge-node/tests/architecture.rs` (`MESH_ONLY`, which keeps refusing the names outside the
adapter); ARC-php-schema-in-shared-crate §3; the glossary entry **Peer type**.

**When it is due.** In step 2. The PHP-hub adapter stays whole and leaves an edge node once its hub
is accepted ([API-hub-link-drops-deleted-nodes §13](../adr/API-hub-link-drops-deleted-nodes.md)).
The removal comes with an ADR that supersedes ARC-php-schema-in-shared-crate §3 and with a new
wording of the glossary entry **Peer type**.
