# Ticket: Peer types and TLS helpers that only tests use are gone

## What to build

`PhpPeerType`, `Direction`, and `is_sub_process` of `crates/imedge-adapter-php-hub/src/mesh.rs` have
no caller outside its tests; the structural test of `imedge-node` names `PhpPeerType` only to keep
it inside the adapter. In the PKI adapter, `tls::peer_tls` and `PeerVerifier::new` serve only tests,
while the composition root builds its TLS with `peer_tls_with`. The whole-branch security review of
2026-11-27 found it (lesser 3): such code is read and kept up as if the node relied on it.

Code of production that only tests call goes, with the tests that hold only it; a test that holds
something else through it moves to what production calls. The structural test keeps refusing the
peer types of the PHP mesh outside the adapter, by a name that still exists or by the literals it
already reads. Behaviour stays.

## Acceptance criteria

- [ ] Given the tree, when `git grep -n 'PhpPeerType\|is_sub_process\|fn peer_tls(' -- crates` runs,
      then it finds nothing, or only a name the structural test refuses outside the adapter, and
      `PeerVerifier::new` has a caller outside tests or is gone.
- [ ] Given a crate other than the PHP-hub adapter that names a peer type of the PHP mesh, when the
      structural test of `imedge-node` runs, then it still fails.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes, and each test removed is
      named in the hand-off with what it held.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/mesh.rs`, `crates/imedge-adapter-pki/src/tls.rs`,
  `crates/imedge-adapter-pki/tests/`, `crates/imedge-node/tests/architecture.rs`
- ARC-php-hub-rows-in-adapter, its *Decision* (clauses 3 and 6) and its *Enforcement*: the boundary
  the structural test holds.
- Glossary: **Peer type**.

## Blocked by

- docs/plan/revision-2026-11-28/07-a-peer-link-carries-the-identity-the-verifier-computed.md

## Mode

unattended under OPS-claude-code-human-merges clause 8; its review checks it against the threats of
the specification (OPS-claude-code-human-merges clause 9). The suite and the structural test decide
it, and one revert undoes it. Stop and hand off when removing the peer types would leave
ARC-php-hub-rows-in-adapter clause 3 or the glossary entry **Peer type** stating what no code holds:
that is the maintainer's to word.
