# Ticket: A node renews its certificate of the hub's CA over its hub link

## What to build

A node keeps its certificate of the hub's CA without an operator while it stays linked. Ticket 15
of this plan built the enrollment of clauses 1 to 8 of
[SEC-enrollment-on-hub-link-port](../../adr/SEC-enrollment-on-hub-link-port.md): a new node
receives its first certificate with a one-time token. This ticket builds its clause 9.

Once two thirds of the certificate's validity have passed, the node makes a new ECDSA P-256 key
and sends a PKCS #10 request of the UUID of its link over the hub link. The hub's CA issues the
renewed certificate with the roles of the current one, and the node keeps it in the files of
`[hub-link]` and uses it from its next link on. The new key never leaves the node. A node whose
certificate has expired renews nothing and enrolls again with a new token.

The renewal is a new message kind of the hub link that requires the role peer. Kinds are only
added, and the node names it among the kinds of its hello (API-hub-node-protocol §5); the kind
declares its role (API-hub-node-protocol §9). Its messages lie in the crate of the protocol
(API-hub-node-protocol §11). The hub's own certificate renews itself already
(SEC-hub-ca-one-online-key §22); the node's renewal follows that pattern on the edge.

The renewal builds on ticket 15 alone, which is done. A node certificate of the hub's CA is valid
for one year (`NODE_VALIDITY`), so the renewal is due well after the rollout. The ticket names
ticket 22 as its blocker so that the frontier offers one ticket of this plan at a time; the
maintainer may drop that blocker to start it earlier.

## Acceptance criteria

- [ ] Given a linked node past two thirds of its certificate's validity, when it renews, then it
      receives a certificate of the hub's CA for a new key, with its UUID and the roles of the
      current certificate, whatever roles its request names.
- [ ] Given a renewed node, when its link ends and it links again, then the hub link comes up with
      the renewed certificate and key.
- [ ] Given a renewal request whose UUID is not the UUID of the link, when the hub reads it, then
      it refuses it and issues nothing.
- [ ] Given a link whose certificate lacks the role peer, when it sends a renewal request, then
      the hub refuses it.
- [ ] Given a renewal that fails before the node wrote its new files, when the node runs on, then
      its current certificate and key stay as they were, and it renews again later.
- [ ] Given a node whose certificate has expired, when it starts, then it renews nothing, and its
      log says that it must enroll again with a new token.
- [ ] Given the ADR's Enforcement, when the tests of this ticket cite
      SEC-enrollment-on-hub-link-port with `Verifies:`, then one of them is the renewal test the
      Enforcement names: a node renews over its hub link, receives a certificate of a new key with
      its roles, and keeps its link.

## Read first

- Touches: `crates/imedge-link/`, `crates/imedge-adapter-hub-link/`,
  `crates/imedge-adapter-node-link/`, `crates/imedge-adapter-pki/`, `crates/imedge-app/`,
  `crates/imedge-node/`, `crates/imedge-hub/`, `docs/ARCHITECTURE.md`
- SEC-enrollment-on-hub-link-port §5, §6, §9; API-hub-node-protocol §2, §5, §9, §11;
  SEC-hub-ca-one-online-key §22; SEC-mtls-node-identity-roles.
- Glossary: **Enrollment**, **Node certificate**, **Certificate role**, **Hub link**.
- The golden path: the enrollment of ticket 15, as `docs/ARCHITECTURE.md` describes it under
  `imedge-adapter-pki` (`enroll.rs`), `imedge-adapter-node-link` (`enroll.rs`), and `imedge-node`
  (`enrollment.rs`), with its pending key and its order of writes; the renewal of the hub's own
  certificate in `crates/imedge-hub/src/ca.rs`; and the message kinds and `required_role` of
  `crates/imedge-link/src/lib.rs`.
- The seam: the hub and an edge node as processes, as
  `crates/imedge-hub/tests/enrollment.rs` runs `imedge-hub` and `imedge enroll`.

## Blocked by

- docs/plan/hub/22-switch-and-rollback-of-the-hub.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, inside the Dev Container.
- The scope is one message kind of the hub link and the files of `[hub-link]` that the node
  replaces. A wrong result costs one revert of the ticket's commits on the `feat/` branch, since
  no real edge host changes.
- It touches certificates and the hub link, which that ADR's clause 8 lets run unattended; the
  review checks it against the threats of the specification. Clause 9 of the accepted ADR decides
  it; it decides no ADR and changes no specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13).
- A wrong result shows as a node whose link fails after its renewal, a certificate with other
  roles than the current one, or a renewal the hub grants another UUID. The criteria prove it
  right.
- Stop when the renewal needs a change of SEC-enrollment-on-hub-link-port or
  API-hub-node-protocol, or when `scripts/check-all.sh` stays red three times for the same cause;
  then leave the state here and hand off.
