# Ticket: A new node enrolls at the hub's CA with a one-time token

## What to build

An operator adds a node without copying a key or a certificate by hand. The operator asks the hub
for a one-time token for the new node and its roles. The node makes its key, sends a request with
the token to the hub's CA of `docs/plan/hub/14-hub-ca-issues-certificates.md`, and receives its
first certificate with its UUID and roles (SEC-mtls-node-identity-roles §8). The token works once
and expires. An edge node of step 1 takes its certificate of the hub's CA the same way before shadow
operation.

The session starts with `propose-adr` for decision 4 of the spec's *ADR impact*: the channel by
which a node without a certificate reaches the CA, since the hub link requires one. No code is
written before the maintainer has reviewed it (NUC-decisions-are-proposed-then-accepted §4).

## Acceptance criteria

- [ ] Given the tests of this ticket that cite the ADR on the channel of enrollment (decision 4 of
      the spec's *ADR impact*) with `Verifies:`, when the change lands, then that ADR's status line
      reads accepted, carrying the maintainer's recorded acceptance of its review, and
      `scripts/check-traceability.sh` passes.
- [ ] Given a one-time token, when a new node enrolls with it, then it receives a certificate of the
      hub's CA with its UUID and the roles the token names.
- [ ] Given a used token, when a second node enrolls with it, then the request is refused.
- [ ] Given an expired token, when a node enrolls with it, then the request is refused.
- [ ] Given an enrollment, when the logs of hub and node are searched for the token, then it is not
      found.
- [ ] Given an enrolled node, when it connects to the hub, then its hub link comes up.
- [ ] Given an edge node that holds a certificate of the PHP hub's CA, when it enrolls, then it
      keeps that certificate for its peer link to the PHP hub.

## Read first

- Touches: `crates/imedge-adapter-pki/`, `crates/imedge-hub/`, `crates/imedge-node/`,
  `crates/imedge-app/`, `docs/ARCHITECTURE.md`, `README.md`
- SEC-mtls-node-identity-roles, API-hub-node-protocol §2, the ADR on the channel that this session
  proposes.
- Glossary: **Enrollment**, **Node certificate**, **Certificate role**.
- The golden path: the commands `csr`, `certificate`, and `trust` of the edge's program, as
  `docs/ARCHITECTURE.md` describes them under `imedge-node`, and the CA of
  `docs/plan/hub/14-hub-ca-issues-certificates.md`.
- The seam: the hub and a new node as processes.

## Blocked by

- docs/plan/hub/14-hub-ca-issues-certificates.md

## Mode

with the human: the session starts with an ADR on the channel of enrollment, which opens a path to
the CA for a node without a certificate, and the maintainer must review it before any code is
written.
