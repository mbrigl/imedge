# Ticket: The hub's CA issues node certificates with UUID and roles, on ECDSA

## What to build

An operator gives each edge node a certificate of the hub's own CA, which the hub link requires
(Q-3). The hub holds a new CA with an ECDSA P-256 key. From a node's request, made by the edge's
command `csr`, it issues the node's certificate with the node UUID as a URI subject alternative
name and the node's roles in their extension (SEC-mtls-node-identity-roles §2, §3, §7). The edge
node installs it beside its certificate of the PHP hub's CA, so that it may hold its peer link to
the PHP hub and its hub link to the Rust hub at once, as shadow operation needs.

The trust stays split by link:

- The hub link accepts only certificates of the hub's CA with UUID and roles, and never the
  transition mode (API-hub-node-protocol §2).
- On the edge's peer links of the PHP mesh, the RSA CA of the PHP hub stays trusted. The transition
  mode follows SEC-mtls-node-identity-roles §6: it "stays on through step 1, while the PHP hub and
  its CA serve Rust edge nodes, and is off by default once the hub has switched and every
  certificate is reissued". This ticket does not change its default; the switch of
  `docs/plan/hub/22-switch-and-rollback-of-the-hub.md` does.

An overview of the hub lists the registered nodes and the peers of the mesh whose certificate still
lacks UUID and roles, so the operator knows when every certificate is reissued.

Decision 3 of the spec's *ADR impact* is proposed as
[SEC-hub-ca-one-online-key](../../adr/SEC-hub-ca-one-online-key.md): how the private key of the
hub's CA lies at rest, how it is backed up, and how the hub takes over the PHP hub's CA and
certificates at the switch. The session reads the proposed ADR, which the maintainer reviews before
code is built on it (NUC-decisions-are-proposed-then-accepted §4). This ticket extends the backup
command of `docs/plan/hub/02-hub-store-in-sqlite.md`, which carries one file, the database copy,
over the admin socket (`ok <length>`): the command copies the CA's `ca.fingerprint` beside the
database copy, and the admin protocol carries more than one file, as SEC-hub-ca-one-online-key §14
says. It never copies `keys/ca.key`.

The hub's own node certificate, which it presents on the hub link and at enrollment, follows the
maintainer's decision of 2026-12-01 (SEC-hub-ca-one-online-key §22): the hub issues it from its
own CA when it creates the CA, with its node UUID and its roles, and renews it like a node
certificate. Its roles include control: an edge node applies an assignment of credentials only
from a hub whose certificate carries the control role (API-hub-node-protocol §9).

The roles extension moves out of the arc of NETWAYS' enterprise number. The maintainer decided on
2026-11-30 that its object identifier lies under the test base `1.3.6.1.4.1.32473`, the enterprise
number IANA reserves for documentation (RFC 5612). A build variable sets the base, so that a
build can change it at any time without a code change. The documentation names the base, the full
object identifier, and the build variable. This ticket takes up the former backlog entry on
the unconfirmed object identifier, which the plan's commit deleted.

## Acceptance criteria

- [ ] Given the tests of this ticket that cite the ADR on the private key of the hub's CA (decision
      3 of the spec's *ADR impact*) with `Verifies:`, when the change lands, then that ADR's status
      line reads accepted, carrying the maintainer's recorded acceptance of its review, and
      `scripts/check-traceability.sh` passes.
- [ ] Given a build without the build variable, when the PKI adapter writes and reads the roles
      extension, then its object identifier lies under `1.3.6.1.4.1.32473`; given a build with the
      variable set to another base, then it lies under that base, and the tests pass with both.
- [ ] Given the documentation of the build, when an operator reads it, then it names the test
      base, the full object identifier of the roles extension, the build variable, and that the
      test base is reserved for documentation and must be replaced before production use.
- [ ] Given the hub's CA and a node's request, when the CA issues the certificate, then it carries
      the node's UUID as a URI and its roles, and is signed with ECDSA P-256.
- [ ] Given an edge node with a certificate of the PHP hub's CA and one of the hub's CA, when it
      runs, then its peer link to the PHP hub comes up with the first and its hub link with the
      second.
- [ ] Given a certificate of the PHP hub's RSA CA, when it is presented on the hub link, then the
      link fails; when it is presented on a peer link of the PHP mesh with the transition mode on,
      then it is accepted as peer only, with a warning.
- [ ] Given a peer whose certificate lacks the admin role, when it makes an administrative call,
      then the call is refused (SEC-mtls-node-identity-roles, *Enforcement*).
- [ ] Given a mesh with one certificate still without UUID and roles, when the overview runs, then
      it lists that certificate with its node, and lists none once it is reissued.
- [ ] Given the PHP hub's own certificate, which carries no UUID and no roles, when the overview
      runs before the operator has accepted the Rust hub, then it lists that certificate, so that
      the transition mode stays on for a rollback
      (`docs/plan/hub/22-switch-and-rollback-of-the-hub.md`).
- [ ] Given the CA's private key, when it lies at rest as the accepted ADR says, then the backup
      holds no copy of it, and the key appears in no log; given the operator's separate copy of
      both key files, the backup's `ca.fingerprint`, and its database copy, when they are
      restored, then the hub starts with its CA (SEC-hub-ca-one-online-key §14).
- [ ] Given a hub that creates its CA, when it starts, then it holds a node certificate of that CA
      with its node UUID and the roles of SEC-hub-ca-one-online-key §22, an edge node accepts it on
      the hub link, and the hub renews it with a new key once two thirds of its validity have
      passed.
- [ ] Given the change, when the doc comment of `ROLES_EXTENSION` in
      `crates/imedge-adapter-pki/src/names.rs` is read, then it names neither the path of this
      ticket nor the extension as provisional.

## Read first

- Touches: `crates/imedge-adapter-pki/`, `crates/imedge-hub/`, `crates/imedge-app/src/peer.rs`,
  `crates/imedge-adapter-php-hub/src/trust.rs`, `crates/imedge-adapter-hub-link/`,
  `crates/imedge-node/src/config.rs`, `crates/imedge-node/src/peer_links.rs`,
  `docs/ARCHITECTURE.md`, `crates/imedge-adapter-pki/src/names.rs` (`ROLES_EXTENSION`),
  `README.md` (*Build, Test & Run*)
- SEC-mtls-node-identity-roles, API-hub-node-protocol §2, OPS-crates-chosen-per-port §9,
  SEC-no-system-libraries §4, SEC-hub-ca-one-online-key (proposed).
- Q-3 of `docs/SPECIFICATION.md`.
- Glossary: **Node certificate**, **Certificate role**, **Peer link**.
- The golden path: the PKI adapter's keys, requests, and CA of tests in
  `crates/imedge-adapter-pki/src/testing.rs`; the commands `csr`, `certificate`, and `trust` of the
  edge's program.
- The seam: the PKI adapter's own tests; the hub and an edge node as processes over the hub link
  and a peer link, as `crates/imedge-node/tests/peer_links.rs` builds them.

## Blocked by

- docs/plan/hub/03-hub-link-registers-an-edge-node.md
- docs/plan/hub/25-rest-json-api-and-compat-calls-of-the-module.md

## Mode

with the human: the session starts with SEC-hub-ca-one-online-key, which the maintainer must review
before any code is written.
