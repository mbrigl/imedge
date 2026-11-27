# Peer types of the PHP mesh and TLS helpers are used by tests alone

**Observed.** `PhpPeerType`, `Direction`, and `is_sub_process` of the PHP-hub adapter's
`mesh.rs` have no caller outside its tests; the structural test of `imedge-node` names
`PhpPeerType` only to keep it inside the adapter. In the PKI adapter, `tls::peer_tls` and
`PeerVerifier::new` serve only tests, while the composition root builds its TLS with
`peer_tls_with`. Such code is read and kept up as if the node relied on it. Found by the
whole-branch security review of 2026-11-27 (lesser 3).

**Where.** `crates/imedge-adapter-php-hub/src/mesh.rs`, `crates/imedge-adapter-pki/src/tls.rs`,
and the list of names in `crates/imedge-node/tests/architecture.rs`.
