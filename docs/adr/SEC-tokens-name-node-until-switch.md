# SEC-tokens-name-node-until-switch: A new node enrolls with a one-time token that only the hub's command issues, and that names its node until the mark of the switch

- **Status:** 🟢 accepted
- **Date:** 2026-12-10
- **Deciders:** Project maintainer
- **Applies to:** the enrollment of a node at the hub's CA, its one-time tokens, their issue and their storage on the hub, the mark of the switch in the hub's configuration, the switch in either mode and the import that ends the MySQL mode where they write that mark, the renewal of a node certificate, the listener of the hub link, and the enrollment command of the edge's program

## Context

[SEC-mtls-node-identity-roles §8](SEC-mtls-node-identity-roles.md) says that a new node receives
its first certificate by enrollment with a one-time token. It does not say how a node without a
certificate reaches the CA. The hub link requires a node certificate on both sides and refuses the
transition mode ([API-hub-link-protocol §2](API-hub-link-protocol.md)).

**What enrollment must give.**

- An operator adds a node without copying a key or a certificate by hand.
- The operator asks the hub for a one-time token for the new node and its roles.
- The node makes its key, sends a request with the token, and receives a certificate with its UUID
  and the roles the token names.
- A used token and an expired token are refused.
- The token appears in no log of the hub or the node.
- An edge node that runs beside the PHP hub enrolls the same way, and keeps its certificate of the
  PHP hub's CA for its peer link to the PHP hub.

**What the PHP project does.** The hub's CA signs a node's request through `ca.sign`, and the
operator moves the request and the certificate with the commands `csr`, `sign`, `certificate`,
and `trust` (`schema/php-hub/mesh-protocol.md`, *Certificates and TLS parameters*). The CA takes
the public key and the subject of the request and replaces every extension. The analysis proposed
"an enrollment token; the node sends its CSR, the CA signs it with the requested roles; then the
normal case holds" ([analysis, section 5](../reference/de/analyse.md)). It also proposed renewal
over the existing connection before expiry.

**Forces.**

- Q-3: a peer is accepted only with a certificate of a trusted CA that carries the expected node
  identity. A token must not let its holder take the identity of a node the hub already knows.
- The threats: "an attacker on the network between nodes (boundary: mTLS)". The hub's CA key and
  node keys are assets. A node without a certificate cannot authenticate the TLS client side, so
  the token is the only proof of the node, and the server side must still authenticate the hub.
- G-9 and the tenants of the hub: a node belongs to one tenant, and it receives only the targets
  and credentials of that tenant.
- Edge nodes open their connections outward, often from behind NAT or a firewall. A channel on
  another port needs another firewall rule at every edge site.
- The edge node carries no HTTP client and no HTTP server. The hub carries the REST adapter on
  `axum` ([OPS-one-crate-per-port §7](OPS-one-crate-per-port.md)). Edge nodes need not
  reach the REST port.
- [SEC-no-system-libraries](SEC-no-system-libraries.md) and Q-2: no new crate that compiles C.
- [SEC-rest-tls-and-tenant-tokens](SEC-rest-tls-and-tenant-tokens.md): REST tokens are stored as
  hashes, shown once, never logged. The hub keeps those hashes in a token file of its state
  directory, apart from the SQLite file and from the MySQL database, and the switch keeps that file.
  An enrollment token has the same needs. No transaction spans that file and the inventory, which
  holds the node's tenant.
- [SEC-hub-ca-one-online-key](SEC-hub-ca-one-online-key.md) decides the custody of the CA key. It
  records and prints the SHA-256 fingerprint of the CA certificate. This ADR only calls the CA.
- Tenants and tokens are managed only by the hub's command over the admin socket. Every REST token
  is bound to exactly one tenant, and tokens are not a REST operation.

**A token without a node UUID before the switch.** The hub refuses a token without a node UUID
for a UUID it already registered (clause 6), so such a token cannot take over a known node.
`Enrollment::fits` of `crates/imedge-app/src/enrollment.rs` asks the inventory for the node's
tenant. Before the switch, that inventory lacks nodes of the PHP hub:

- in SQLite mode, the hub's own `nodes` table holds none of them before the import of the PHP
  hub's database;
- in SQLite mode, it lacks every node the PHP hub registers after that import, during shadow
  operation;
- in MySQL mode, the shadow operation runs on a copy of the PHP hub's database, which lacks every
  node the PHP hub registers after the copy.

So a token without a node UUID would enroll the UUID of an edge node of the PHP mesh that never
linked to the Rust hub. Its holder would obtain a certificate of the hub's CA with that node's
UUID, and the Rust hub would accept it on its hub link as that node. That is the takeover of a
node's identity that Q-3 and clause 6 exist to prevent, here after an operator's error. The PHP
mesh does not trust the hub's CA, so the takeover would reach the Rust hub alone. Hence no token
without a node UUID while a PHP hub may hold nodes this hub does not know, in either mode.

**Where the mark of the switch lives.** The hub cannot tell from its state whether a PHP hub may
still hold nodes it does not know. In either mode the switch rewrites the hub's configuration in
its step 8 and keeps the configuration of the shadow operation beside it
(`crates/imedge-app/src/switch.rs`). A failure from there on puts the kept copy back. The
runbook's rollback restores the kept copy for a new shadow operation. The switch also copies the
PHP hub's certificates into `php-ca/` of the state directory. That copy stays after a failed
switch, and the runbook removes it at the acceptance. A mark in the configuration that the switch
writes therefore follows the switch, its undo, and the rollback. The directory `php-ca/` does not.

A hub in MySQL mode ends that mode by one import of its database into SQLite, with the
configuration of the hub in SQLite mode (`crates/imedge-hub/src/import.rs`). The import reads the
database that `[store.mysql]` of a file names, such as the configuration of the hub in MySQL mode.
It changes nothing in that file. A rollback to the MySQL mode runs on that configuration again, as
the switch in MySQL mode left it. A mark that the import writes into the configuration of the hub
in SQLite mode therefore changes nothing for that rollback. The same command also imports the
PHP hub's database for a shadow operation in SQLite mode, while the PHP hub runs on. That import
must write no mark.

A hub in MySQL mode that has switched runs on the PHP hub's database, with the PHP hub stopped.
After its own switch that hub knows every node, so its switch writes the mark as well. The kept
configuration of the shadow operation in MySQL mode lacks the mark, as it does in SQLite mode. A
rollback to the shadow operation in MySQL mode therefore runs without the mark. A later import that
ends the MySQL mode writes the mark into the configuration of the hub in SQLite mode, which the
switch did not write.

A new installation in SQLite mode has no PHP hub and never switches
(`docs/manual/04-constellation-c.md`). The hub cannot tell it from a hub in shadow operation. Its
operator sets the mark by hand, or names each node with `--node`.

## Decision

We will let only the hub's command issue enrollment tokens, each naming its node while a PHP hub
may hold nodes unknown to the hub. A node without a certificate enrolls with a token over TLS
on the hub link's port, under an ALPN protocol of its own.

1. **Listener.**
   - The hub's listener must choose the TLS configuration by the ALPN protocol of the client hello.
   - A handshake under `imedge-link/1` must follow
     [API-hub-link-protocol §2](API-hub-link-protocol.md) unchanged.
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
   - They must travel in the framing of
     [API-hub-link-protocol §3](API-hub-link-protocol.md), with a frame bound
     of 64 KiB.
   - The request must carry the token's identifier, the token's secret, and a PKCS #10 request.
   - The response must carry the node certificate and the CA certificate, or a defined error.
3. **The token.**
   - The hub must make a token's secret from 32 random bytes of the operating system's generator.
   - The text an operator receives must hold the token's identifier, its secret, and the SHA-256
     fingerprint of the hub's CA certificate, which
     [SEC-hub-ca-one-online-key §6](SEC-hub-ca-one-online-key.md) records.
   - The hub must show this text once, when it issues the token.
   - A token must name exactly one tenant and its roles, and it may name one node UUID.
   - A hub must refuse to issue a token without a node UUID while its configuration lacks the mark
     of clause 10. This holds in SQLite mode and in MySQL mode.
   - Its refusal must name this rule. The hub must then issue nothing.
   - A hub whose configuration holds the mark may issue a token without a node UUID.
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
10. **The mark of the switch.**
    - The mark of the switch is a setting of the hub's configuration. It says that no PHP hub holds
      a node that this hub does not know.
    - The switch in SQLite mode must write the mark into the configuration it writes.
    - The switch in MySQL mode must write the mark into the configuration it writes.
    - The configuration of the shadow operation that the switch keeps must lack the mark, in
      either mode. So the undo of a failed switch and the runbook's rollback take the mark away
      with it.
    - The import that ends the MySQL mode, by
      [DAT-mysql-mode-ends-with-rest §10](DAT-mysql-mode-ends-with-rest.md), must write the mark
      into the configuration of the hub in SQLite mode.
    - That import must leave the configuration of the hub in MySQL mode unchanged. So a rollback
      to the MySQL mode runs on it as the switch in MySQL mode left it.
    - An import that cannot tell the end of the MySQL mode from the import of a shadow operation
      must write no mark.
    - No other step of the hub may write the mark.
    - The operator of a new installation without a PHP hub may set the mark by hand.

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
  available beside enrollment;
- a token without a node UUID that a hub issued before the rule of clause 3 on the mark held,
  which enrolls under clause 6 until it expires, 7 days at most.

## Latitude

- The names of the commands that issue a token and enroll a node. They need no ADR.
- The text form of a token, within clause 3. It needs no ADR.
- The name and the form of the setting that marks the switch, within clause 10. They need no ADR.
- The wording of the refusal of clause 3, as long as it names the rule. It needs no ADR.
- How the import tells the end of the MySQL mode from the import of a shadow operation, such as
  an option of its command, within clause 10. It needs no ADR.
- Whether the hub reads the mark at its start alone or also while it runs. The switch and the
  import write it before the hub's next start. It needs no ADR.
- The values of the bounds in clause 7 and of the deletion delay in clause 4, as long as each stays
  at or below the value named. They need no ADR.

## Alternatives considered

- **The REST interface issues enrollment tokens** (once decided, then superseded). A REST token of
  the role `admin` would issue an enrollment token for its own tenant, never with the role admin.
  An admin of a tenant would then enroll nodes without the hub's administrator. It contradicts the
  rule that tokens are not a REST operation. It also puts the issue of credentials into the
  interface for integrators, and adds routes, tests, and a threat to Q-3. No REST route was built.
- **A token may omit the node UUID at any time** (once decided, then superseded). The refusal of
  clause 6 then rests on an inventory that lacks the nodes of the PHP hub before the switch. One
  operator's missing `--node` takes over a node's identity at the Rust hub.
- **A separate HTTPS endpoint after EST (RFC 7030).** A standard with `/simpleenroll` and
  `/simplereenroll`. It brings an HTTP client to the edge node, a new port to every edge site's
  firewall, and an HTTP route beside the REST interface. EST authenticates a client without a
  certificate by HTTP Basic over server-authenticated TLS, which is what clause 1 does with less.
- **Enrollment through the REST port.** The REST adapter already runs on the hub. Edge nodes then
  reach the REST port, which is meant for integrators, and the edge node needs an HTTP client.
- **Offline signing through the REST interface or the command line only.** No new channel. The
  operator still copies the request and the certificate by hand, which enrollment ends. It stays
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
- **The enrollment refuses a UUID of the PHP mesh that the hub can read.** In shadow operation the
  hub reads the PHP hub's nodes from the database that `php.toml` names, and after the switch the
  certificates under `php-ca/signed/`. It keeps tokens without a node UUID for every other node.
  It needs the shadow hub in SQLite mode to read the PHP hub's MySQL database at each enrollment,
  a credential and a dependency the hub does not need there otherwise.
- **A token always names its node.** It is the simplest rule and needs no mark. It makes every
  operator, a new installation's too, learn each node's UUID before its enrollment.
- **The behaviour stays, and the runbook's rule is the whole defence.** It costs nothing. One
  operator's error then still takes over a node's identity at the Rust hub, which Q-3 forbids.
- **The directory `php-ca/` as the mark.** The switch writes it already. It stays after a failed
  switch, though, and the runbook removes it at the acceptance. The hub would issue a token
  without a node UUID before the switch, and refuse it after the acceptance.
- **A file of the switch in the state directory as the mark.** It keeps the configuration free of
  a setting the operator sets. The undo and the rollback would need a step of their own to remove
  it, where the configuration's kept copy takes the mark away already.
- **The refusal in SQLite mode alone.** A hub in MySQL mode would issue a token without a node
  UUID. The shadow operation in MySQL mode on a copy then keeps the gap, with the runbook's rule
  as its defence.
- **The import that ends the MySQL mode as the only writer in MySQL mode.** A hub in MySQL mode
  would refuse a token without a node UUID after its switch, until that import. It knows every
  node from its switch on, so that refusal would cost a `--node` and protect nothing.
- **The runbook of the end of the MySQL mode sets the mark by hand.** It needs no change of the
  import. Every installation of constellation B then depends on a step by hand, and a mark set by
  hand is the one way to reopen the gap.
- **Refuse a token without a node UUID at the enrollment as well, while the mark is missing.** It
  also refuses a token issued before the rule held. Clause 3 places the refusal at the issue, and
  a token lives 7 days at most.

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
- [SEC-rest-tls-and-tenant-tokens](SEC-rest-tls-and-tenant-tokens.md), on REST tokens bound to one
  tenant.
- `crates/imedge-app/src/enrollment.rs` (`Enrollment::fits`), `crates/imedge-app/src/switch.rs`
  (the steps of the switch and their undo), and `crates/imedge-hub/src/switch.rs`
  (`switched_config`, the copy into `php-ca/`).
- `crates/imedge-hub/src/import.rs` (`import`, which refuses a configuration in MySQL mode and
  reads its source through `[store.mysql]`), and the import test of a database that a Rust hub in
  MySQL mode wrote, `crates/imedge-hub/tests/import.rs`.
- The runbook of the switch, its acceptance, and its rollback in
  `docs/manual/06-parallel-operation.md`.

## Consequences

- Positive:
  - Q-3 holds from the first certificate: the token names the roles and the tenant, and the CA
    ignores what the request asks for.
  - A token cannot take over a known node, since a known UUID needs a token that names it.
  - An operator's missing `--node` does not take over the identity of a node of the PHP mesh at a
    hub before the switch, in SQLite mode or in MySQL mode.
  - The rule sits at the issue, so the operator learns it at once, not at a node's enrollment.
  - The mark follows the switch, its undo, and the rollback without a step of its own, in either
    mode.
  - A hub in MySQL mode issues a token without a node UUID from its switch on, once it knows
    every node.
  - The end of the MySQL mode needs no step by hand for the mark, so an installation of
    constellation B does not meet the refusal after it.
  - The token travels only inside TLS to the pinned CA, so an attacker on the network learns
    nothing of it.
  - Edge sites need no new firewall rule, and the edge node needs no HTTP client.
  - The hub link stays as strict as
    [API-hub-link-protocol §2](API-hub-link-protocol.md) makes it.
  - Renewal needs no operator while the node stays linked.
  - There is one way to issue a token, over the admin socket. The REST interface holds no
    operation that issues a credential.
- Negative / trade-offs:
  - The hub's listener chooses its configuration per handshake, so one code path decides between
    a strict and an open handshake. A test must hold that choice.
  - The token is a long text, since it carries the fingerprint of the CA.
  - A second package of messages, `imedge.enroll.v1`, joins the crate `imedge-link`, with the same
    rules of compatibility.
  - A node that stays unlinked past its certificate's expiry needs a new token.
  - Every edge node that runs beside the PHP hub is known to the hub through the PHP hub's nodes,
    so each needs a token that names its UUID: one token per node at the rollout.
  - An admin of a tenant cannot add a node alone. The hub's administrator issues each token.
  - The operator of a hub before the switch names each node's UUID at the issue.
  - A new installation in SQLite mode refuses a token without a node UUID until its operator sets
    the mark.
  - An operator who sets the mark by hand during shadow operation reopens the gap. So does an
    operator who tells the import of a shadow operation that it ends the MySQL mode.
  - The import writes the configuration of the hub in SQLite mode, beside the database.
- Follow-ups:
  - The validity of a certificate of the hub's CA, which clause 9 measures in thirds.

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
- Tests of the issue over the admin socket assert:
  - a hub in SQLite mode without the mark refuses a token without a node UUID, names the rule,
    and lists no new token;
  - the same hub issues a token that names a node, and that node enrolls with it;
  - a hub in SQLite mode with the mark issues a token without a node UUID;
  - a hub in MySQL mode without the mark refuses a token without a node UUID, names the rule, and
    lists no new token;
  - the same hub in MySQL mode issues a token that names a node, and that node enrolls with it.
- A test of the switch in SQLite mode asserts that the configuration it writes holds the mark. It
  also asserts that the kept configuration of the shadow operation lacks it.
- A test of the switch in MySQL mode asserts that the configuration it writes holds the mark. It
  also asserts that the kept configuration of the shadow operation lacks it.
- Tests of the import against MariaDB assert:
  - the import that ends the MySQL mode writes the mark into the configuration of the hub in
    SQLite mode;
  - the hub in SQLite mode on that configuration issues a token without a node UUID;
  - that import leaves the configuration of the hub in MySQL mode unchanged;
  - the import of a shadow operation writes no mark.
- A test of the admin socket asserts three things (`crates/imedge-adapter-admin/tests/admin.rs`).
  The hub's command issues a token once with its text. It lists the token without its secret. It
  revokes the token once.
- The test of the REST routes, `the_routes_are_exactly_those_the_core_derives` of
  `crates/imedge-adapter-rest/tests/interface.rs`, probes the paths of enrollment tokens. It must
  fail on a route that serves one.
- A test searches the logs of the hub and the node after an enrollment for the token's secret and
  fails when it finds it.
- A test of the token file asserts that it holds only the digest of a token's secret.

The tests that cite it today:

- `crates/imedge-adapter-admin/src/tokens.rs`:
  `an_enrollment_token_is_kept_as_a_digest_and_used_once` and
  `an_enrollment_token_is_revoked_unused_and_deleted_a_week_past_its_expiry`.
- `crates/imedge-adapter-admin/tests/admin.rs`:
  `the_command_issues_lists_and_revokes_an_enrollment_token` and
  `the_command_issues_a_token_without_a_node_once_the_switch_is_marked`.
- `crates/imedge-adapter-hub-link/src/renew.rs`:
  `a_link_renews_a_due_certificate_and_no_expired_one`.
- `crates/imedge-adapter-node-link/src/enroll.rs`:
  `ten_refusals_within_a_minute_refuse_the_source_for_the_rest_of_it` and
  `the_drops_are_logged_once_a_minute_with_their_count`.
- `crates/imedge-adapter-rest/tests/interface.rs`: `the_routes_are_exactly_those_the_core_derives`.
- `crates/imedge-app/src/enrollment.rs`:
  `a_token_enrolls_once_and_a_repeat_with_the_same_key_gets_the_same_certificate`,
  `a_wrong_secret_an_unknown_and_an_expired_token_are_refused_alike`,
  `a_token_enrolls_only_the_node_it_may`, `a_repeat_records_the_node_a_stopped_hub_did_not`,
  `a_token_serves_one_request_of_many_at_once`,
  `a_renewal_keeps_the_links_node_and_roles_and_refuses_another_node_or_no_peer`,
  `a_repeat_records_the_nodes_certificate_as_the_latest_again`, and
  `a_run_that_loses_the_token_records_the_winners_certificate`.
- `crates/imedge-hub/src/config.rs`:
  `the_mark_of_the_switch_is_missing_unless_the_configuration_sets_it` and
  `the_source_of_an_import_is_the_section_store_mysql_of_a_file`.
- `crates/imedge-hub/tests/enrollment.rs`:
  `a_token_enrolls_a_new_node_once_whose_hub_link_then_comes_up`,
  `a_hub_without_the_mark_of_the_switch_issues_only_tokens_that_name_their_node`,
  `an_expired_a_revoked_and_a_wrong_token_are_refused`,
  `the_listener_chooses_by_the_alpn_protocol_of_the_client_hello`,
  `the_enrollment_runs_within_its_bounds`, and
  `the_edges_program_enrolls_at_the_hubs_program_and_repeats_a_lost_run`.
- `crates/imedge-hub/tests/import.rs`:
  `the_import_of_shadow_operation_leaves_the_php_hubs_own_files_out` and
  `the_import_command_takes_a_database_a_rust_hub_in_mysql_mode_wrote`.
- `crates/imedge-hub/tests/renewal.rs`:
  `a_node_renews_over_its_hub_link_and_links_again_with_the_renewed_certificate`,
  `the_hub_refuses_a_request_of_another_uuid_and_issues_the_links_roles_alone`,
  `the_hub_refuses_the_renewal_of_a_certificate_without_the_role_peer`, and
  `a_node_whose_renewal_failed_after_the_issue_receives_the_same_certificate_again`.
- `crates/imedge-hub/tests/switch.rs`:
  `the_switch_in_mysql_mode_stops_the_php_hub_first_and_the_rollback_keeps_the_rows`,
  `the_switch_refuses_and_changes_nothing_where_it_cannot_stop_the_php_hub_or_another_hub_writes`,
  and
  `the_switch_in_sqlite_mode_imports_after_the_stop_into_a_database_that_replaces_the_shadow_one`.
- `crates/imedge-link/src/enroll.rs`: `a_token_text_reads_back_and_shows_its_secret_nowhere_else`
  and `a_request_shows_no_secret`.
- `crates/imedge-link/src/lib.rs`: `each_message_kind_declares_the_role_it_requires`.
- `crates/imedge-link/tests/contract.rs`:
  `the_enrollment_keeps_its_golden_frames_its_schema_and_its_frame_bound`.
- `crates/imedge-node/src/enrollment.rs`:
  `the_added_section_names_the_hub_and_the_files_and_keeps_the_rest` and
  `the_enrollment_gives_no_pending_file_that_is_no_key`.
- `crates/imedge-node/src/no_follow.rs`:
  `a_directory_is_owned_and_empty_only_of_its_user_and_without_entries`.
- `crates/imedge-node/src/renewal.rs`:
  `a_pending_key_of_the_certificate_is_taken_up_and_another_left`.
- `crates/imedge-node/tests/enroll.rs`:
  `an_edge_node_enrolls_and_keeps_its_certificate_of_the_php_hubs_ca`,
  `a_node_refuses_a_hub_of_another_ca_than_its_token_names`,
  `a_node_refuses_a_certificate_of_another_node_or_another_key`,
  `a_node_refuses_another_node_of_the_hubs_ca_that_plays_the_hub`,
  `a_node_refuses_files_of_the_hub_link_that_are_those_of_the_mesh`,
  `a_run_that_does_not_end_leaves_its_key_for_the_next_run`,
  `an_enrollment_as_root_gives_its_files_to_the_service_user`,
  `a_service_user_the_files_cannot_be_given_to_stops_the_enrollment_before_the_token`,
  `an_enrollment_as_root_refuses_a_pending_key_of_a_third_user`,
  `an_enrollment_as_root_refuses_a_directory_the_service_user_cannot_write_to`, and
  `a_directory_swapped_for_a_link_during_the_enrollment_leads_no_write_elsewhere`.
- `crates/imedge-node/tests/renewal.rs`:
  `a_failed_renewal_keeps_the_files_and_the_node_renews_again_later` and
  `a_node_whose_certificate_expired_renews_nothing_and_must_enroll_again`.
