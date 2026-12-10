# SEC-enrollment-tokens-by-hub-command: A new node enrolls with a one-time token that only the hub's command issues

- **Status:** ⚪ superseded by [SEC-tokens-name-node-until-switch](SEC-tokens-name-node-until-switch.md)
- **Date:** 2026-12-07
- **Deciders:** Project maintainer
- **Applies to:** the enrollment of a node at the hub's CA, its one-time tokens and their storage on the hub, the renewal of a node certificate, the listener of the hub link, and the enrollment command of the edge's program
- **Supersedes:** [SEC-enrollment-on-hub-link-port](SEC-enrollment-on-hub-link-port.md)

## Context

[SEC-enrollment-on-hub-link-port](SEC-enrollment-on-hub-link-port.md) decides how a node without a
certificate enrolls at the hub's CA. Its clause 3 also lets the REST interface issue enrollment
tokens. A REST token of the role `admin` issues a token for its own tenant, never with the role
admin. Its *Enforcement* names a test that a token issued over REST never carries the role admin
or another tenant.

On 2026-12-01 the maintainer decided that tenants and tokens are managed only by the hub's
command over the admin socket. Every REST token is bound to exactly one tenant, and tokens are
not a REST operation. The hub's tickets built the issue, the list, and the revocation of
enrollment tokens over the admin socket alone (`imedge-hub enrollment`). No REST route issues an
enrollment token, and no test of such a token exists. The accepted ADR thus asks for what the code
and the later decision exclude. The backlog entry `enrollment-tokens-not-issued-over-rest` records
the conflict.

An accepted ADR is not edited, and the record supersedes a whole ADR, not one clause. This ADR
therefore restates SEC-enrollment-on-hub-link-port with its clause numbers. It changes clause 3,
its *Out of scope*, and its *Enforcement*, and leaves every other clause as it stands. The
context, the alternatives, and the sources of the old ADR keep their weight and are not repeated
here.

The maintainer has not been asked the questions of the `propose-adr` skill for this proposal. It
was written unattended, in the rework after the review of the branch `feat/hub`, from the
maintainer's decision of 2026-12-01.

## Decision

We will let a node without a certificate enroll with a one-time token that the hub's command
issues. The node enrolls over TLS on the port of the hub link, under an ALPN protocol of its own.

1. **Listener.**
   - The hub's listener must choose the TLS configuration by the ALPN protocol of the client hello.
   - A handshake under `imedge-link/1` must follow
     [API-hub-node-protocol §2](API-hub-node-protocol.md) unchanged.
   - A handshake under `imedge-enroll/1` must present the hub's node certificate and the CA
     certificate, and must not request a client certificate. The hub's node certificate is the one
     [SEC-hub-ca-one-online-key §22](SEC-hub-ca-one-online-key.md) has the hub issue itself.
   - The listener must refuse a handshake that names neither protocol.
   - A connection under `imedge-enroll/1` must carry one enrollment request and its response, and
     the hub must then close it.
   - The hub must accept no other message kind on such a connection.
2. **Messages.**
   - The enrollment request and its response must be Protocol Buffers messages of the package
     `imedge.enroll.v1`, in the crate `imedge-link`.
   - They must travel in the framing of [API-hub-node-protocol §3](API-hub-node-protocol.md), with a
     frame bound of 64 KiB.
   - The request must carry the token's identifier, the token's secret, and a PKCS #10 request.
   - The response must carry the node certificate and the CA certificate, or a defined error.
3. **The token.**
   - The hub must make a token's secret from 32 random bytes of the operating system's generator.
   - The text an operator receives must hold the token's identifier, its secret, and the SHA-256
     fingerprint of the hub's CA certificate, which
     [SEC-hub-ca-one-online-key §6](SEC-hub-ca-one-online-key.md) records.
   - The hub must show this text once, when it issues the token.
   - A token must name exactly one tenant and its roles, and it may name one node UUID.
   - A token must expire 24 hours after its issue by default, and at most 7 days after it. The
     operator may name another time within that bound.
   - Only the hub's command over the admin socket on the hub host may issue, list, or revoke an
     enrollment token.
   - The hub's command may issue a token with any roles.
   - The REST interface must offer no operation on enrollment tokens.
   - The hub's administrator may revoke an unused token with the hub's command. The hub must
     refuse a revoked token at once.
4. **Storage.**
   - The hub must store only the SHA-256 digest of a token's secret, beside its identifier, tenant,
     roles, node UUID, expiry, and state.
   - The hub must keep these rows in its token file, beside the hashes of the REST tokens.
   - The hub must never keep these rows in the SQLite database or the MySQL database.
   - The row of a used token must also hold the SHA-256 digest of its public key.
   - The row of a used token must also hold the certificate the hub issued.
   - The hub must compare digests in constant time.
   - The hub must delete a row once its token has expired for 7 days.
5. **The node's side.**
   - The node must make a new ECDSA P-256 key for its certificate of the hub's CA.
   - The key must never leave the node.
   - The node must verify the hub's chain against the CA certificate whose fingerprint matches
     the fingerprint in the token.
   - The node must refuse any other CA.
   - The node must write the CA certificate, its new certificate, and the hub's UUID from the hub's
     certificate into its configuration.
   - The node must leave its key and its certificate of the PHP hub's CA untouched.
6. **Issue.**
   - The hub must verify the signature of the PKCS #10 request.
   - The CA must take only the public key and the node UUID from the request, and the roles from
     the token.
   - The hub must refuse a request whose UUID differs from the UUID the token names.
   - The hub must refuse a token without a node UUID for a UUID the hub already registered.
   - The hub must refuse a request whose UUID the hub registered for another tenant.
   - The hub must write in this order, and answer only after both writes:
     1. mark the token used in the token file, with the digest of the public key and the issued
        certificate, and sync the file;
     2. record the node and its tenant in the inventory.
   - The hub must answer a repeat of the same token with the same public key by the certificate it
     issued, until the token expires. It must recognise such a repeat before the refusals above.
   - At such a repeat, the hub must record the node and its tenant when the inventory lacks them.
     A crash between the two writes thus ends in a whole enrollment on the node's next attempt.
   - The hub must refuse every other use of a used token.
7. **Bounds.**
   - The hub must hold at most 16 connections under `imedge-enroll/1` at once.
   - The hub must end such a connection 10 seconds after it accepted it.
   - After 10 refused enrollment requests from one source address within one minute, the hub must
     refuse that address for the rest of that minute.
   - An enrollment connection must never delay the accept of a hub link.
8. **Logs.**
   - The hub and the node must never log a token's secret or the text that holds it.
   - The hub must log each enrollment with the token's identifier, the node UUID, the source
     address, and the outcome.
9. **Renewal.**
   - A node must renew its certificate of the hub's CA over its hub link once two thirds of its
     validity have passed.
   - The renewal request must carry a PKCS #10 request of a new key with the UUID of the link.
   - The renewal message kind must require the role peer.
   - The hub must issue the renewed certificate with the roles of the current one.
   - A node whose certificate has expired must enroll again with a new token.

**Out of scope:**

- the custody and backup of the CA key, which
  [SEC-hub-ca-one-online-key](SEC-hub-ca-one-online-key.md) decides;
- the issue and renewal of the hub's own node certificate, which
  [SEC-hub-ca-one-online-key §22](SEC-hub-ca-one-online-key.md) decides;
- the length of certificate validity and revocation, as
  [SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md) leaves them;
- a change of a node's roles or tenant after enrollment;
- a later delegation of the issue of tokens to an administrator of a tenant;
- the signing by hand of a request with the commands `csr` and `certificate`, which stays
  available beside enrollment.

## Latitude

- The names of the commands that issue a token and enroll a node. They need no ADR.
- The text form of a token, within clause 3. It needs no ADR.
- The values of the bounds in clause 7 and of the deletion delay in clause 4, as long as each stays
  at or below the value named. They need no ADR.

## Alternatives considered

- **The REST routes, as SEC-enrollment-on-hub-link-port decides.** An admin of a tenant enrolls
  nodes without the hub's administrator. It contradicts the maintainer's decision that tokens are
  not a REST operation. It also puts the issue of credentials into the interface for integrators,
  and adds routes, tests, and a threat to Q-3.
- **Keep the accepted ADR and the backlog entry.** It costs nothing now. The record then keeps a
  duty that nobody builds, with the authority of an accepted ADR.
- **Restate the clause at the next normalization.** The normalization drops the clause at no extra
  cost. Until then the conflict stands, and a session that follows the record builds the routes.
- **A short ADR that supersedes only the REST lines.** The record supersedes whole ADRs, so every
  other clause of the old ADR would lose its force at the flip.
- **The alternatives of SEC-enrollment-on-hub-link-port.** They stand as that ADR weighs them.

## Sources / Prior art

- [SEC-enrollment-on-hub-link-port](SEC-enrollment-on-hub-link-port.md), its *Context*, its
  *Alternatives considered*, and its *Sources / Prior art*, which this ADR restates.
- [SEC-rest-tokens-per-tenant](SEC-rest-tokens-per-tenant.md), on REST tokens bound to one tenant.
- The backlog entry `docs/backlog/enrollment-tokens-not-issued-over-rest.md`.

## Consequences

- Positive:
  - The record says what the code does: one way to issue a token, over the admin socket.
  - The REST interface holds no operation that issues a credential.
  - The consequences of SEC-enrollment-on-hub-link-port hold unchanged otherwise.
- Negative / trade-offs:
  - An admin of a tenant cannot add a node alone. The hub's administrator issues each token.
  - The restatement repeats eight clauses that do not change.
  - The flip moves 36 `Verifies:` markers in 13 files from the old ADR to this one, since
    `scripts/check-traceability.sh` fails a marker that cites a superseded ADR.
- Follow-ups:
  - The flip of the status lines moves the citations of SEC-enrollment-on-hub-link-port in the
    same change: the markers, the comments of the crates, the overview, and the README.
  - The deletion of the backlog entry on the REST routes of enrollment tokens.
  - The test of the REST routes gains the paths of enrollment tokens among those it probes.
  - The follow-ups of SEC-enrollment-on-hub-link-port carry over, except the REST coverage of
    enrollment tokens.

## Enforcement

Tests cite this ADR with `Verifies:`.

- Integration tests run a hub and a new node over TCP. They assert:
  - a token enrolls a node with the UUID of its request and the roles and tenant of the token,
    whatever roles the request names;
  - a used, an expired, and a revoked token are refused;
  - a repeat of the same token with the same public key returns the same certificate;
  - a token without a node UUID is refused for a UUID the hub registered;
  - a hub whose CA does not match the fingerprint in the token is refused by the node;
  - a handshake under `imedge-link/1` without a client certificate fails;
  - a handshake that names neither `imedge-link/1` nor `imedge-enroll/1` fails;
  - a hub link message sent under `imedge-enroll/1` is refused;
  - a seventeenth concurrent connection under `imedge-enroll/1` is refused, and a connection is
    closed 10 seconds after its accept;
  - an eleventh refused request from one address within a minute is refused before the token is
    read;
  - a stalled enrollment connection does not delay a hub link;
  - a hub stopped between the two writes of clause 6 records the node at the repeat of the token
    with the same public key;
  - a node renews over its hub link, receives a certificate of a new key with its roles, and keeps
    its link;
  - an edge node with a certificate of the PHP hub's CA keeps it after enrollment.
- A test of the admin socket asserts three things (`crates/imedge-adapter-admin/tests/admin.rs`).
  The hub's command issues a token once with its text. It lists the token without its secret. It
  revokes the token once.
- The test of the REST routes, `the_routes_are_exactly_those_the_core_derives` of
  `crates/imedge-adapter-rest/tests/interface.rs`, must probe the paths of enrollment tokens and
  fail on a route that serves one. It gains those paths with the flip of the status line.
- A test searches the logs of the hub and the node after an enrollment for the token's secret and
  fails when it finds it.
- A test of the token file asserts that it holds only the digest of a token's secret.
