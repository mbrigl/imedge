# Ticket: The server name of a peer is built in one place

## What to build

`Mesh::connect` in `crates/imedge-adapter-php-hub/src/link.rs` builds the TLS server name of the
peer it links to with `ServerName::try_from(peer.to_string())`. The verifier of the PKI adapter
reads the expected node from that name, and `imedge_adapter_pki::tls::server_name` builds it the
same way, but only tests call it. The rule that a peer's server name is its UUID written as a DNS
name lives in two crates. The whole-branch security review of 2026-11-27 found it (lesser 2).

The PKI adapter, whose verifier reads the name, builds it, and `Mesh::connect` calls that. A link
still presents and expects the same name, so a peer sees no change.

## Acceptance criteria

- [ ] Given the tree, when `git grep -n 'ServerName::try_from' -- crates/imedge-adapter-php-hub`
      runs, then it finds nothing outside tests.
- [ ] Given a node that links to a peer by its UUID, when the link opens, then the tests of
      `crates/imedge-adapter-php-hub/tests/links.rs` and
      `crates/imedge-adapter-pki/tests/peer_tls.rs` pass unchanged, the case of a peer that presents
      another UUID included.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/link.rs`, `crates/imedge-adapter-pki/src/tls.rs`
- SEC-mtls-node-identity-roles and ARC-php-hub-rows-in-adapter (clause 4: the adapter builds on the
  shared checks of the PKI adapter), each *Decision* and *Enforcement*.

## Blocked by

- None (can start immediately)

## Mode

unattended under OPS-claude-code-human-merges clause 8, which lets tickets on peer links run so; its
review checks it against the threats of the specification (OPS-claude-code-human-merges clause 9).
The existing tests of the links and of the verifier decide it, and one revert undoes it. A changed
name shows as a refused link in those tests. Stop and hand off when a test of a refused peer has to
change.
