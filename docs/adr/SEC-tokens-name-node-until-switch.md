# SEC-tokens-name-node-until-switch: A new node enrolls with a one-time token that only the hub's command issues, and that names its node until the mark of the switch

- **Status:** 🟡 proposed
- **Date:** 2026-12-09
- **Deciders:** Project maintainer
- **Applies to:** the enrollment of a node at the hub's CA, its one-time tokens, their issue and their storage on the hub, the mark of the switch in the hub's configuration, the switch in either mode and the import that ends the MySQL mode where they write that mark, the renewal of a node certificate, the listener of the hub link, and the enrollment command of the edge's program
- **Supersedes:** [SEC-enrollment-tokens-by-hub-command](SEC-enrollment-tokens-by-hub-command.md)

## Context

[SEC-enrollment-tokens-by-hub-command §6](SEC-enrollment-tokens-by-hub-command.md) has the hub
refuse a token without a node UUID for a UUID the hub already registered. A token cannot take
over a known node that way. `Enrollment::fits` of `crates/imedge-app/src/enrollment.rs` asks the
inventory for the node's tenant. Before the switch, that inventory lacks nodes of the PHP hub:

- in SQLite mode, the hub's own `nodes` table holds none of them before the import of the PHP
  hub's database;
- in SQLite mode, it lacks every node the PHP hub registers after that import, during shadow
  operation;
- in MySQL mode, the shadow operation runs on a copy of the PHP hub's database, which lacks every
  node the PHP hub registers after the copy.

So a token issued without `--node` enrolls the UUID of an edge node of the PHP mesh that never
linked to the Rust hub. Its holder obtains a certificate of the hub's CA with that node's UUID, and
the Rust hub accepts it on its hub link as that node. This is the takeover of a node's identity
that Q-3 and clause 6 exist to prevent, here after an operator's error. The PHP mesh does not trust
the hub's CA, so the takeover reaches the Rust hub alone. Ticket 05 of the plan
`takeover-hardening` records the finding, verified at 4202ab3f, in the commit that adds the
ticket ("docs(plan): ticket 05 of takeover-hardening, a generic token enrolls no node of the PHP
mesh"). Until a rule lands, the README and the manual tell the operator to issue each such
token with `--node`.

The ticket put four rules to the maintainer:

1. the hub's command refuses to issue a token without a node UUID while the hub runs in SQLite
   mode before the switch;
2. the enrollment refuses a token without a node UUID for a UUID of the PHP mesh that the hub can
   read;
3. a token always names its node;
4. the behaviour stays, and the runbook's rule is the whole defence.

On 2026-12-09 the maintainer chose rule 1, for SQLite mode. On 2026-12-10, after a review of the
first draft, the maintainer widened it to MySQL mode: no token without a node UUID while a PHP hub
may hold nodes this hub does not know. The same day the maintainer named the three steps that
write the mark of the switch:

- the switch in SQLite mode;
- the switch in MySQL mode;
- the import that ends the MySQL mode, by
  [DAT-mysql-mode-ends-with-rest §10](DAT-mysql-mode-ends-with-rest.md).

The rule changes clause 3 of the accepted ADR, which lets a token name a node. An accepted ADR is
not edited, and the record supersedes a whole ADR, not one clause. This ADR therefore restates
SEC-enrollment-tokens-by-hub-command with its clause numbers. It changes these parts:

- the lead sentence of the *Decision*, which now says that a token names its node;
- clause 3;
- the new clause 10;
- the *Out of scope* and the *Latitude*;
- the *Enforcement*: its new tests, and the bullet on the REST routes, which states as present
  what the old text gained at its flip.

It leaves every other clause as it stands, under its number. The context, the alternatives, and
the sources of the old ADR, and of
[SEC-enrollment-on-hub-link-port](SEC-enrollment-on-hub-link-port.md) before it, keep their
weight and are not repeated here. Clauses 1 and 2 cite
[API-hub-link-drops-deleted-nodes](API-hub-link-drops-deleted-nodes.md), which superseded the
API-hub-node-protocol of the old text with the same clause numbers.

The hub cannot tell from its state today whether a PHP hub may still hold nodes it does not know.
In either mode the switch rewrites the hub's configuration in its step 8 and keeps the
configuration of the shadow operation beside it (`crates/imedge-app/src/switch.rs`). A failure
from there on puts the kept copy back. The runbook's rollback restores the kept copy for a new
shadow operation. The switch also copies the PHP hub's certificates into `php-ca/` of the state
directory. That copy stays after a failed switch, and the runbook removes it at the acceptance. A
mark in the configuration that the switch writes therefore follows the switch, its undo, and the
rollback. The directory `php-ca/` does not.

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

The maintainer chose the rule from the ticket's options and widened it after the review. The
maintainer added the switch in MySQL mode as a writer of the mark at the acceptance, on
2026-12-10. The other questions of the `propose-adr` skill were not put to the maintainer. The ADR
was drafted unattended, as the ticket's first step, and revised unattended after the decisions of
2026-12-10.

## Decision

We will let only the hub's command issue enrollment tokens, each naming its node while a PHP hub
may hold nodes unknown to the hub. A node without a certificate enrolls with a token over TLS
on the hub link's port, under an ALPN protocol of its own.

1. **Listener.**
   - The hub's listener must choose the TLS configuration by the ALPN protocol of the client hello.
   - A handshake under `imedge-link/1` must follow
     [API-hub-link-drops-deleted-nodes §2](API-hub-link-drops-deleted-nodes.md) unchanged.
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
     [API-hub-link-drops-deleted-nodes §3](API-hub-link-drops-deleted-nodes.md), with a frame bound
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
- a token without a node UUID that the hub issued before this ADR, which enrolls under clause 6
  until it expires.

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

- **The enrollment refuses a UUID of the PHP mesh that the hub can read** (the ticket's rule 2).
  In shadow operation the hub reads the PHP hub's nodes from the database that `php.toml` names,
  and after the switch the certificates under `php-ca/signed/`. It keeps tokens without a node UUID
  for every other node. It needs the shadow hub in SQLite mode to read the PHP hub's MySQL
  database at each enrollment, a credential and a dependency the hub does not need there today.
  The maintainer did not choose it.
- **A token always names its node** (the ticket's rule 3). It is the simplest rule and needs no
  mark. It makes every operator, a new installation's too, learn each node's UUID before its
  enrollment. The maintainer did not choose it.
- **The behaviour stays, and the runbook's rule is the whole defence** (the ticket's rule 4). It
  costs nothing. One operator's error then still takes over a node's identity at the Rust hub,
  which Q-3 forbids. The maintainer did not choose it.
- **The directory `php-ca/` as the mark.** The switch writes it already. It stays after a failed
  switch, though, and the runbook removes it at the acceptance. The hub would issue a token
  without a node UUID before the switch, and refuse it after the acceptance.
- **A file of the switch in the state directory as the mark.** It keeps the configuration free of
  a setting the operator sets. The undo and the rollback would need a step of their own to remove
  it, where the configuration's kept copy takes the mark away already.
- **The refusal in SQLite mode alone** (the first draft of 2026-12-09). A hub in MySQL mode would
  issue a token without a node UUID. The shadow operation in MySQL mode on a copy then keeps the
  gap, with the runbook's rule as its defence. The maintainer widened the rule to MySQL mode on
  2026-12-10.
- **The import that ends the MySQL mode as the only writer in MySQL mode** (the draft of
  2026-12-10). A hub in MySQL mode would refuse a token without a node UUID after its switch,
  until that import. It knows every node from its switch on, so that refusal would cost a `--node`
  and protect nothing. The maintainer added the switch in MySQL mode at the acceptance.
- **The runbook of the end of the MySQL mode sets the mark by hand** (the review's first option).
  It needs no change of the import. Every installation of constellation B then depends on a step
  by hand, and a mark set by hand is the one way to reopen the gap. The maintainer chose the
  import.
- **Refuse a token without a node UUID at the enrollment as well, while the mark is missing.** It
  also refuses a token issued before this ADR. Rule 1 places the refusal at the issue, and a token
  lives 7 days at most.
- **The alternatives of SEC-enrollment-tokens-by-hub-command and of
  SEC-enrollment-on-hub-link-port.** They stand as those ADRs weigh them.

## Sources / Prior art

- [SEC-enrollment-tokens-by-hub-command](SEC-enrollment-tokens-by-hub-command.md) and
  [SEC-enrollment-on-hub-link-port](SEC-enrollment-on-hub-link-port.md), their *Context*, their
  *Alternatives considered*, and their *Sources / Prior art*, which this ADR restates.
- Ticket 05 of the plan `takeover-hardening`, in the commit that adds it ("docs(plan): ticket 05
  of takeover-hardening, a generic token enrolls no node of the PHP mesh"): its finding and the
  four rules it put to the maintainer.
- The maintainer's decisions of 2026-12-09 and 2026-12-10, and the review of the first draft,
  which found the end of the MySQL mode missing from clause 10. At the acceptance on 2026-12-10,
  the maintainer added the switch in MySQL mode to the writers of the mark.
- `crates/imedge-app/src/enrollment.rs` (`Enrollment::fits`), `crates/imedge-app/src/switch.rs`
  (the steps of the switch and their undo), and `crates/imedge-hub/src/switch.rs`
  (`switched_config`, the copy into `php-ca/`), read at 4202ab3f.
- `crates/imedge-hub/src/import.rs` (`import`, which refuses a configuration in MySQL mode and
  reads its source through `[store.mysql]`), and the import test of a database that a Rust hub in
  MySQL mode wrote, `crates/imedge-hub/tests/import.rs`.
- The runbook of the switch, its acceptance, and its rollback in
  `docs/manual/06-parallel-operation.md`.

## Consequences

- Positive:
  - An operator's missing `--node` no longer takes over the identity of a node of the PHP mesh at
    a hub before the switch, in SQLite mode or in MySQL mode.
  - The rule sits at the issue, so the operator learns it at once, not at a node's enrollment.
  - The mark follows the switch, its undo, and the rollback without a step of its own, in either
    mode.
  - A hub in MySQL mode issues a token without a node UUID from its switch on, once it knows
    every node.
  - The end of the MySQL mode needs no step by hand for the mark, so an installation of
    constellation B does not meet the refusal after it.
  - The consequences of SEC-enrollment-tokens-by-hub-command hold unchanged otherwise.
- Negative / trade-offs:
  - The operator of a hub before the switch names each node's UUID at the issue.
  - A new installation in SQLite mode refuses a token without a node UUID until its operator sets
    the mark.
  - An operator who sets the mark by hand during shadow operation reopens the gap. So does an
    operator who tells the import of a shadow operation that it ends the MySQL mode.
  - The import gains a write of the configuration of the hub in SQLite mode, which it does not
    write today.
  - The test of the import of a database that a Rust hub in MySQL mode wrote issues a token
    without a node UUID in MySQL mode. It names the node from then on.
  - The restatement repeats eight clauses that do not change.
  - The flip moves 42 `Verifies:` markers in 14 files from the old ADR to this one, since
    `scripts/check-traceability.sh` fails a marker that cites a superseded ADR. Every clause keeps
    its number, so a cited clause moves with its identifier alone.
- Follow-ups:
  - The flip of the status lines moves the citations of SEC-enrollment-tokens-by-hub-command in
    the same change: the markers, the comments of the crates, the overview, the README, and the
    manual.
  - The README's *Enrolling a node at the Rust hub* and step 2 of the enrollment in
    `docs/manual/04-constellation-c.md` state the rule and the mark, and cite the ticket no more.
  - The setup of a new installation in SQLite mode sets the mark.
  - The runbook of the switch, in `docs/manual/06-parallel-operation.md`, says that the switch
    writes the mark in either mode.
  - The runbook of the end of the MySQL mode, in `docs/manual/03-constellation-b.md`, says that
    the import writes the mark. It also says that the hub in MySQL mode issues each token with
    `--node` until its switch.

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
