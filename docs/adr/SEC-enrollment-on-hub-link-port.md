# SEC-enrollment-on-hub-link-port: A new node enrolls with its one-time token on the port of the hub link

- **Status:** ⚪ superseded by [SEC-enrollment-tokens-by-hub-command](SEC-enrollment-tokens-by-hub-command.md)
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the enrollment of a node at the hub's CA, its one-time tokens and their storage on the hub, the renewal of a node certificate, the listener of the hub link, and the enrollment command of the edge's program

## Context

[SEC-mtls-node-identity-roles §8](SEC-mtls-node-identity-roles.md) says that a new node receives
its first certificate by enrollment with a one-time token. It does not say how a node without a
certificate reaches the CA. The hub link requires a node certificate on both sides and refuses the
transition mode ([API-hub-node-protocol §2](API-hub-node-protocol.md)). That ADR leaves the channel
of enrollment out of scope. The hub plan (`docs/plan/hub/spec.md`, *ADR impact*, decision 4) asks
for it before the enrollment ticket (`docs/plan/hub/15-enrollment-with-a-one-time-token.md`).

What the ticket asks:

- An operator adds a node without copying a key or a certificate by hand.
- The operator asks the hub for a one-time token for the new node and its roles.
- The node makes its key, sends a request with the token, and receives a certificate with its UUID
  and the roles the token names.
- A used token and an expired token are refused.
- The token appears in no log of the hub or the node.
- An edge node of step 1 enrolls the same way and keeps its certificate of the PHP hub's CA for its
  peer link to the PHP hub.

What the PHP project does: the hub's CA signs a node's request through `ca.sign`, and the operator
moves the request and the certificate with the commands `csr`, `sign`, `certificate`, and `trust`
(`schema/php-hub/mesh-protocol.md`, *Certificates and TLS parameters*). The CA takes the public key
and the subject of the request and replaces every extension. The analysis proposed "an enrollment
token; the node sends its CSR, the CA signs it with the requested roles; then the normal case
holds" ([analysis, section 5](../reference/de/analyse.md)). It also proposed renewal over the
existing connection before expiry.

Forces:

- Q-3: a peer is accepted only with a certificate of a trusted CA that carries the expected node
  identity. A token must not let its holder take the identity of a node the hub already knows.
- The threats: "an attacker on the network between nodes (boundary: mTLS)". The hub's CA key and
  node keys are assets. A node without a certificate cannot authenticate the TLS client side, so
  the token is the only proof of the node, and the server side must still authenticate the hub.
- G-9 and the hub plan's tenants: a node belongs to one tenant, and it receives only the targets
  and credentials of that tenant.
- Edge nodes open their connections outward, often from behind NAT or a firewall
  ([API-hub-node-protocol](API-hub-node-protocol.md), *Context*). A channel on another port needs
  another firewall rule at every edge site.
- The edge node carries no HTTP client and no HTTP server. The hub carries the REST adapter on
  `axum` ([OPS-crates-chosen-per-port §7](OPS-crates-chosen-per-port.md)). Edge nodes need not
  reach the REST port.
- [SEC-no-system-libraries](SEC-no-system-libraries.md) and Q-2: no new crate that compiles C.
- [SEC-rest-tokens-per-tenant](SEC-rest-tokens-per-tenant.md): REST tokens are stored as hashes,
  shown once, never logged. The hub plan keeps those hashes in a token file of the hub's state
  directory, apart from the SQLite file and from the MySQL database, and the switch keeps that
  file. An enrollment token has the same needs. No transaction spans that file and the inventory,
  which holds the node's tenant.
- [SEC-hub-ca-one-online-key](SEC-hub-ca-one-online-key.md) decides the custody of the CA key. It
  records and prints the SHA-256 fingerprint of the CA certificate. This ADR only calls the CA.

The candidates:

1. **A message on the hub link before the node has a certificate.** The hub's listener accepts a
   TLS handshake without a client certificate and then takes one enrollment request. It reuses the
   port, the framing, and the schema of the hub link. It needs the listener to tell such a
   handshake apart from a hub link, which must still require a client certificate.
2. **An HTTPS endpoint on the hub, in the manner of EST (RFC 7030).** EST's `/simpleenroll` takes a
   PKCS #10 request over TLS with server authentication and, without a client certificate, HTTP
   Basic authentication. `/simplereenroll` renews with the existing certificate. It is a standard,
   but it brings an HTTP client to the edge node and a port the edge site must reach.
3. **Offline signing through the REST interface or the hub's command line.** The operator carries
   the request to the hub and the certificate back. It needs no new channel. It is today's PHP
   procedure, and the ticket asks to end the copying by hand.

## Decision

We will let a node without a certificate enroll with a one-time token over TLS on the port of the
hub link. The enrollment runs under an ALPN protocol of its own.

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
   - The hub's command line on the hub host may issue a token with any roles.
   - The REST interface must let only a token of the role `admin` issue an enrollment token.
   - The REST interface must issue an enrollment token only for the tenant of the REST token, and
     never with the role admin.
   - An admin may revoke an unused token, and the hub must refuse a revoked token at once.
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
- the signing by hand of a request with the commands `csr` and `certificate`, which stays
  available beside enrollment.

## Latitude

- The names of the commands that issue a token and enroll a node. They need no ADR.
- The text form of a token, within clause 3. It needs no ADR.
- The values of the bounds in clause 7 and of the deletion delay in clause 4, as long as each stays
  at or below the value named. They need no ADR.

## Alternatives considered

- **A separate HTTPS endpoint after EST (RFC 7030).** A standard with `/simpleenroll` and
  `/simplereenroll`. It brings an HTTP client to the edge node, a new port to every edge site's
  firewall, and an HTTP route beside the REST interface. EST authenticates a client without a
  certificate by HTTP Basic over server-authenticated TLS, which is what clause 1 does with less.
- **Enrollment through the REST port.** The REST adapter already runs on the hub. Edge nodes then
  reach the REST port, which the hub plan meant for integrators, and the edge node needs an HTTP
  client.
- **Offline signing through the REST interface or the command line only.** No new channel. The
  operator still copies the request and the certificate by hand, which the ticket ends. It stays
  available through the commands `csr` and `certificate`.
- **An enrollment message on a hub link with an optional client certificate.** One protocol only.
  The hub link's verifier then admits a handshake without a certificate, and every message kind
  needs a check that the peer is authenticated. A slip there opens the hub link, against Q-3.
- **A separate port for enrollment.** It keeps the hub link's listener as it is. Every edge site
  needs a second firewall rule for one connection per node.
- **ACME (RFC 8555) with external account binding.** It binds a new account to a key the CA hands
  out of band, close to a one-time token. Its challenges prove control of a domain name, which a
  node UUID does not have, and it needs HTTP and JWS on both sides.
- **The digest of the CA's public key in the token, in place of the certificate's fingerprint.**
  It survives a reissue of the CA certificate with the same key. The operator would then see two
  hashes of one CA, since the hub records and prints the certificate's fingerprint. A token lives
  7 days at most, so a reissue during its life is rare.
- **The node trusts the hub on first use, without a digest of the CA in the token.** A shorter
  token. An attacker on the network takes the first connection, learns the token, and enrolls in
  the node's place.
- **The operator installs the CA certificate before enrollment with the command `trust`.** It
  works, and it is one more file to copy by hand. The fingerprint in the token pins the same CA.
- **Channel binding of the request to the TLS session with `tls-exporter` (RFC 9266).** It stops a
  relay of a request to another hub. The pinned CA already stops it, and the token works once. It
  adds a step to every client.
- **A slow password hash for the token's secret.** It protects a guessable secret. A secret of 32
  random bytes cannot be guessed, so SHA-256 suffices, as for the REST tokens.
- **Renewal by a new token.** No renewal path on the hub link. Every renewal needs an operator,
  and a missed one cuts the node off.
- **The node keeps its key at renewal.** EST allows it. A new key limits what a stolen key is
  worth, at the cost of one key generation per renewal.

## Sources / Prior art

- [RFC 7030, Enrollment over Secure Transport](https://www.rfc-editor.org/rfc/rfc7030):
  `simpleenroll` (section 4.2.1), `simplereenroll` (section 4.2.2), HTTP-based client
  authentication over server-authenticated TLS (section 3.2.3), and the binding of a request to
  the TLS session through `tls-unique` (section 3.5).
- [RFC 9266, Channel Bindings for TLS 1.3](https://www.rfc-editor.org/rfc/rfc9266): `tls-unique`
  is not defined for TLS 1.3, and `tls-exporter` takes its place.
- [RFC 8555, ACME](https://www.rfc-editor.org/rfc/rfc8555#section-7.3.4): external account binding
  (section 7.3.4) and the finalization of an order by a PKCS #10 request (section 7.4).
- Kubernetes, kubelet TLS bootstrapping:
  <https://kubernetes.io/docs/reference/access-authn-authz/kubelet-tls-bootstrapping/>:
  a node without a certificate authenticates by a bootstrap token of limited use, sends a request,
  and rotates its certificate before expiry.
- [`tokio-rustls` 0.26](https://docs.rs/tokio-rustls/latest/tokio_rustls/): `LazyConfigAcceptor`
  and `StartHandshake`, which hand the client hello to the server before it chooses a
  configuration.
- `rustls` `ClientHello::alpn`:
  <https://docs.rs/rustls/latest/rustls/server/struct.ClientHello.html>:
  the ALPN protocols of the client hello.
- The PHP CA's behaviour: `schema/php-hub/mesh-protocol.md`, *Connection set-up* and *Certificates
  and TLS parameters*.
- [Analysis, section 5](../reference/de/analyse.md): enrollment token, short validity, renewal over
  the existing connection.
- The hub plan, `docs/plan/hub/spec.md`, *ADR impact* and *Implementation decisions*.

## Consequences

- Positive:
  - Q-3 holds from the first certificate: the token names the roles and the tenant, and the CA
    ignores what the request asks for.
  - A token cannot take over a known node, since a known UUID needs a token that names it.
  - The token travels only inside TLS to the pinned CA, so an attacker on the network learns
    nothing of it.
  - Edge sites need no new firewall rule, and the edge node needs no HTTP client.
  - The hub link stays as strict as [API-hub-node-protocol §2](API-hub-node-protocol.md) makes it.
  - Renewal needs no operator while the node stays linked.
- Negative / trade-offs:
  - The hub's listener chooses its configuration per handshake, so one code path decides between
    a strict and an open handshake. A test must hold that choice.
  - The token is a long text, since it carries the fingerprint of the CA.
  - A second package of messages, `imedge.enroll.v1`, joins the crate `imedge-link`, with the same
    rules of compatibility.
  - A node that stays unlinked past its certificate's expiry needs a new token.
  - Every edge node of step 1 is known to the hub through the PHP hub's nodes, so each needs a
    token that names its UUID: one token per node at the rollout.
- Follow-ups:
  - The glossary's **Enrollment** gains the token's binding to tenant and roles, and a term for the
    renewal.
  - The architecture overview gains the enrollment on the hub's listener and the rows of the
    tokens.
  - The REST coverage gains the issue and revocation of enrollment tokens.
  - The validity of a certificate of the hub's CA, which clause 9 measures in thirds.
  - The runbook of a restore says that a restored token file makes a token used after the backup
    unused again until it expires, 7 days at most, and tells the operator to revoke such tokens.

## Enforcement

Tests cite this ADR with `Verifies:`.

- Integration tests run a hub and a new node over TCP. They assert:
  - a token enrolls a node with the UUID of its request and the roles and tenant of the token,
    whatever roles the request names;
  - a used, an expired, and a revoked token are refused;
  - a repeat of the same token with the same public key returns the same certificate;
  - a token without a node UUID is refused for a UUID the hub registered;
  - a token issued over REST never carries the role admin or another tenant;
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
- A test searches the logs of the hub and the node after an enrollment for the token's secret and
  fails when it finds it.
- A test of the token file asserts that it holds only the digest of a token's secret.
