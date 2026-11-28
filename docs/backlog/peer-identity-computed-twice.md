# The identity of a peer is computed twice, under two policies

**Observed.** The TLS verifier of the PKI adapter identifies a peer under the policy of the trust
domain its certificate chains to (`identify` in `tls.rs`). Once the handshake is done,
`Mesh::identify` of the PHP-hub adapter reads the certificate again and identifies the peer under
the one `TransitionMode` of the mesh, whichever CA issued it. The two agree today only because
the verifier refuses a certificate without a URI from any CA but the hub's before the link sees
it. A change to either side lets them diverge without a test failing: a link could then take a
peer for another identity or other roles than the verifier accepted. The link would carry the
identity the verifier computed instead. Found by the whole-branch security review of 2026-11-27
(lesser 4).

**Where.** `crates/imedge-adapter-pki/src/tls.rs` (`identify`) and
`crates/imedge-adapter-php-hub/src/link.rs` (`Mesh::identify`).
