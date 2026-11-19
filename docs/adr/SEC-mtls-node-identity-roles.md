# SEC-mtls-node-identity-roles: Peer links verify node identity and roles in the certificate

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** peer links, node certificates, the CA, and every remote procedure call

## Context

The PHP node accepts any certificate of a trusted CA for any node, gives every incoming connection
administrative rights, and leaves its permission extension unused
([analysis, section 5](../reference/de/analyse.md)).
Q-3 asks for the opposite. PHP nodes take part in the mesh until the migration ends.

## Decision

We will require a node certificate with the expected node UUID and check its roles before every
remote procedure call.

1. Every peer link requires a client certificate of a trusted CA, in both directions.
2. A node certificate carries the node UUID as a URI subject alternative name.
3. A node certificate carries its roles peer, control, or admin in an extension.
4. Each RPC namespace declares the role it requires, and the dispatcher checks it before the call.
5. A transition mode accepts certificates without UUID and roles as peer only and logs a warning.
6. The transition mode stays on through step 1, while the PHP hub and its CA serve Rust edge
   nodes, and is off by default once the hub has switched and every certificate is reissued.
7. New keys are ECDSA P-256; signatures of the existing RSA CA use `ring`.
8. A new node receives its first certificate by enrollment with a one-time token.

**Out of scope:** certificate revocation and the length of certificate validity.

## Latitude

None.

## Alternatives considered

- **Keep the PHP behaviour** — any certificate holder could run administrative calls.
- **Pin fingerprints for every peer** — does not scale to many nodes.

## Sources / Prior art

- [Analysis, section 5](../reference/de/analyse.md)

## Consequences

- Positive: administrative calls need an explicit role.
- Negative / trade-offs: every certificate of a PHP node is reissued before the transition mode
  ends.
- Follow-ups: revocation and automatic renewal.

## Enforcement

Integration tests assert that a peer without a trusted certificate, with a wrong UUID, or without
the admin role cannot run an administrative call. They cite this ADR with `Verifies:`.
