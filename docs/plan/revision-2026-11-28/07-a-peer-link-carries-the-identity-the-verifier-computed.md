# Ticket: A peer link carries the identity the verifier computed

## What to build

The TLS verifier of the PKI adapter identifies a peer under the policy of the trust domain its
certificate chains to (`identify` in `crates/imedge-adapter-pki/src/tls.rs`). Once the handshake is
done, `Mesh::identify` in `crates/imedge-adapter-php-hub/src/link.rs` reads the certificate again
and identifies the peer under the mesh's one `TransitionMode`, whichever CA issued it. The two agree
only because the verifier refuses a certificate without a URI from any CA but the hub's before the
link sees it. The whole-branch security review of 2026-11-27 found it (lesser 4).

The identity and the roles the verifier accepted reach the link, and the link computes none of its
own. A peer the verifier accepts is known to the link by the same node and roles; a peer it refuses
never reaches the link, as today.

## Acceptance criteria

- [ ] Given a certificate of the hub's CA without the node UUID as a URI, under the transition mode,
      when a link opens, then the link knows the peer by the identity the verifier gave, with the
      peer role alone, and logs the warning once, as today.
- [ ] Given a certificate of another trusted CA that carries a UUID and roles, when a link opens,
      then a test holds that the link knows the peer by that UUID and those roles, and that no
      second reading of the certificate decides them.
- [ ] Given the existing tests of the verifier and of the links, when they run, then each passes
      unchanged.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-adapter-pki/src/tls.rs`, `crates/imedge-adapter-php-hub/src/link.rs`,
  `crates/imedge-adapter-php-hub/src/trust.rs` (`TransitionMode::identify`, `takes_as_transitional`,
  the second policy), `crates/imedge-node/src/peer_links.rs`
- SEC-mtls-node-identity-roles, read in full, since the ticket moves where an identity is decided;
  ARC-php-hub-rows-in-adapter clause 4.
- The threats of `docs/SPECIFICATION.md` that name peer links.

## Blocked by

- docs/plan/revision-2026-11-28/06-the-server-name-of-a-peer-is-built-in-one-place.md

## Mode

unattended under OPS-claude-code-human-merges clause 8; its review checks it against the threats of
the specification (OPS-claude-code-human-merges clause 9). A test decides each criterion, and one
revert undoes it. A wrong identity shows as a link that takes a peer for another node or other roles
in the tests of the links. Stop and hand off when carrying the identity needs the verifier's API to
change in a way SEC-mtls-node-identity-roles does not cover, or when rustls offers no way to hand
the identity on.
