# API-node-renews-over-hub-link: An edge node asks the hub over its hub link to renew its certificate

- **Status:** 🟢 accepted
- **Date:** 2026-12-06
- **Deciders:** Project maintainer
- **Applies to:** the renewal of a node certificate over the hub link, the message kinds RenewCertificate and CertificateRenewed and the kinds of the Welcome of `imedge-link`, `renew.rs` of `imedge-adapter-hub-link`, the renewal in `imedge-adapter-node-link`, `Renewal` in `enrollment.rs` of `imedge-app`, and `renewal.rs` of `imedge-node`

## Context

[SEC-enrollment-on-hub-link-port §9](SEC-enrollment-on-hub-link-port.md) has a node renew its
certificate of the hub's CA over its hub link once two thirds of its validity have passed. Its
request carries a PKCS #10 request of a new key with the UUID of the link. The renewal message
kind requires the role peer, and the hub issues the renewed certificate with the roles of the
current one. Ticket 27 of the hub plan (`docs/plan/hub/27-renewal-over-the-hub-link.md`) builds
it.

[API-hub-node-protocol](API-hub-node-protocol.md) does not carry such a message:

- [API-hub-node-protocol §1](API-hub-node-protocol.md) lets only the hub call an operation over
  the link; the edge node answers.
- [API-hub-node-protocol §9](API-hub-node-protocol.md) has the hub accept from an edge node only
  the hello, stream answers, acknowledgements, responses, and health reports.
- [API-hub-node-protocol §5](API-hub-node-protocol.md) has a sender use a new message kind only
  where the peer announced it in its hello. The hub sends no hello; its welcome names a version
  alone.

The maintainer allowed additive changes of the protocol within `imedge.link.v1` without asking,
and asked the session to record them (decision 18 of 2026-12-01). API-hub-node-protocol is
accepted, and an accepted project ADR changes only by supersession
([NUC-decisions-are-proposed-then-accepted §6](NUC-decisions-are-proposed-then-accepted.md)).
This ADR adds the renewal to the hub link and supersedes nothing, as
[API-hub-calls-edge-nodes](API-hub-calls-edge-nodes.md) adds the calls.

Forces:

- Q-3: a peer is accepted only with a certificate of a trusted CA that carries the expected node
  identity. A renewal must not give a node another UUID or another role.
- The threats: an attacker on the network between nodes, bounded by mTLS. The renewal travels
  inside the hub link's mTLS, whose certificate names the node.
- An edge node and its hub link stay up without an operator. A certificate that expires while
  the node is linked cuts it off until an operator enrolls it again.
- A node keeps its key and certificate in two files. No rename replaces two files at once.
- [SEC-hub-ca-one-online-key §22](SEC-hub-ca-one-online-key.md) renews the hub's own certificate
  in the same pattern, without a hub link.

## Decision

We will let an edge node ask the hub over its hub link to renew its certificate of the hub's CA.
The request and the answer are messages of `imedge.link.v1`.

1. **Message kinds.**
   - The request `RenewCertificate` must be the message kind 15 of the frame. It must carry an
     id, a deadline, and a PKCS #10 request as a PEM document.
   - The answer `CertificateRenewed` must be the message kind 16. It must carry the request's id,
     and either the renewed certificate or why the hub refused.
   - The answer must say whether the hub refused for good, in a field `enroll_again`.
   - The renewal must require the role peer
     ([API-hub-node-protocol §9](API-hub-node-protocol.md)).
2. **Announcement.**
   - The welcome must name the message kinds beyond the first release that the hub takes from a
     node, in a new field `kinds`.
   - A node must name the kind 15 in its hello where it renews over the link.
   - A node must send a request only where the hub's welcome names the kind 15.
   - The hub must send an answer only where the node's hello names the kind 15.
   - The hub must accept the request from an edge node beside the messages
     [API-hub-node-protocol §9](API-hub-node-protocol.md) names.
   - The hub must call no operation of the node through the renewal
     ([API-hub-node-protocol §1](API-hub-node-protocol.md)).
3. **The hub.**
   - The hub must check the role peer of the link's certificate before it issues.
   - The hub must refuse a request whose node UUID is not the UUID of the link's certificate.
   - The hub's CA must record the latest certificate of each node, and the one the latest
     replaced.
   - The hub must renew only the certificate its CA recorded last for the node.
   - The link's certificate is sometimes the one the latest replaced, with a request of the
     latest one's key. The hub must then answer with the latest certificate again, and issue
     nothing. A node whose answer was lost, came late, or failed to be kept thus asks again, on
     the same link or on the next one.
   - On a link the hub has sent no certificate on, the hub must refuse any other certificate for
     good, and issue nothing. Its refusal must say that the node must enroll again.
   - The repeat of an enrollment must record the certificate the node holds as its latest again.
   - The hub's backup must copy the record, which holds certificates alone, and a restore must
     put it back.
   - The hub's CA must hold an exclusive lock of the record from its read to its last write. Its
     writers thus record one after the other.
   - The hub must hold a shared lock of the record while it reads a certificate's standing or
     copies the record into a backup.
   - The hub's CA must take only the public key from the request, and the node UUID and the roles
     from the link's certificate.
   - The hub must record the renewed certificate as the node's latest, as at an enrollment.
   - The hub must issue at most one certificate per link. Only a certificate the hub sent, issued
     afresh or again, counts as the link's renewal.
   - The hub must run one renewal of a link at a time.
   - On a link that has renewed, the hub must still answer the replaced certificate's request of
     the latest one's key with the latest certificate again.
   - On a link that has renewed, the hub must refuse any other request until the next link, not
     for good, and issue nothing.
   - The hub must drop a request whose deadline has passed before its CA issues, and issue
     nothing for it ([API-hub-node-protocol §4](API-hub-node-protocol.md)).
   - The hub must answer a request that does not hold with a refusal, and keep the link.
4. **The node.**
   - The node must make a new ECDSA P-256 key for a renewal. It must keep that key beside its key
     as a pending key until it keeps a certificate of it.
   - The node must ask with that key on each try, across links and restarts.
   - The node must keep a renewed certificate only where the CA of its `[hub-link]` issued it.
   - The node must keep a renewed certificate only where it carries the node's UUID, the new key,
     and the roles of the current certificate.
   - The node must keep a renewed certificate only where it expires later than the current one.
   - The node must keep a renewed certificate only where it is valid now. It must allow for the
     few minutes by which the CA dates the start of a certificate back.
   - The node must write the pending key before its first request, and the certificate once it
     keeps one. It must sync each file and rename it into place.
   - The node must rename the pending key into the key's place last.
   - At its start, the node must take up a pending key that holds the key of the certificate
     where the key does not.
   - Once it has kept a renewed certificate, the node must end its current link once, in order.
     It must then link again at once with the renewed certificate.
   - After a failed renewal, the node must keep its current certificate and key.
   - The node must then renew again after a delay on the same link, or on its next link. Where
     the hub had issued already, it receives the same certificate again on either.
   - After a refusal for good, the node must renew no more. It must log once that it must enroll
     again with a new token.
   - A node whose certificate has expired must send no request, and must log that it has to
     enroll again with a new token.
   - The node must log a warning once per link where its renewal is due and the welcome does
     not name the kind 15. Its certificate then expires unrenewed.

**Out of scope:**

- the validity of a node certificate and when a renewal is due, which
  [SEC-enrollment-on-hub-link-port §9](SEC-enrollment-on-hub-link-port.md) decides;
- the renewal of the hub's own certificate, which
  [SEC-hub-ca-one-online-key §22](SEC-hub-ca-one-online-key.md) decides;
- a change of a node's roles or tenant at a renewal;
- revocation of the certificate a renewal replaces.

## Latitude

- The deadline of the request and the delay after a failed renewal. They need no ADR.
- The texts of a refusal. They need no ADR.

## Alternatives considered

- **The hub calls the node to renew.** The hub sees the link's certificate and could ask the
  node for a request once it is due. It fits
  [API-hub-node-protocol §1](API-hub-node-protocol.md) without an exception. The node's clock and
  files then follow the hub's call. A node linked to a hub of an older build would never renew,
  and SEC-enrollment-on-hub-link-port §9 makes the node the one that renews.
- **Renewal on a connection of its own under `imedge-enroll/1`, authenticated by the current
  certificate.** It keeps the hub link as it is. The enrollment's listener requests no client
  certificate, so it would need a second open path to tell a renewal apart, against
  [SEC-enrollment-on-hub-link-port §1](SEC-enrollment-on-hub-link-port.md).
- **The node announces the renewal in its hello, the hub nothing.** No new field in the welcome.
  A node would send its request to a hub of an older build too. That hub ignores a kind it does
  not know, so the node waits for an answer that never comes, on every link.
- **Any valid certificate of the node renews.** It needs no record and survives a lost answer.
  The holder of a key a renewal replaced, stolen or left on an old disk, could then renew it
  without end, and fork the node's identity.
- **Only the latest certificate renews, without the replaced one's second ask.** Any failure
  after the hub issued would end the node's renewal: a lost or late answer, a write that fails,
  a stop before the write, or a clock that runs behind. Each node would then need an operator.
  The replaced certificate gains nothing new from its second ask: only the node holds the key of
  the latest certificate.
- **No limit per link.** Since the hub renews only the latest certificate, a link's certificate
  can make the CA issue once at most: after that, it is the replaced one. The limit adds no bound
  on the CA. It exists so that a further request on a link that received a certificate, issued
  afresh or again, whose certificate is the replaced one, receives the refusal until the next
  link instead of the refusal for good.
- **The node writes the certificate first and makes its key then.** It needs no pending key. The
  key would then not fit the certificate between the two writes, and a node stopped there could
  not link.
- **The node keeps its key.** [SEC-enrollment-on-hub-link-port](SEC-enrollment-on-hub-link-port.md)
  rejects it: a new key limits what a stolen key is worth.

## Sources / Prior art

- [RFC 7030, Enrollment over Secure Transport](https://www.rfc-editor.org/rfc/rfc7030):
  `simplereenroll` (section 4.2.2), a renewal authenticated by the current certificate, whose
  identity the CA keeps.
- Kubernetes, kubelet certificate rotation:
  <https://kubernetes.io/docs/tasks/tls/certificate-rotation/>: the kubelet asks for a new
  certificate as its current one nears expiry, and uses it for its next connections.
- [SEC-hub-ca-one-online-key §22](SEC-hub-ca-one-online-key.md): the hub renews its own
  certificate with a new key at two thirds of its validity.
- The enrollment's order of writes with a pending key, `crates/imedge-node/src/enrollment.rs`.

## Consequences

- Positive:
  - A linked node keeps its certificate without an operator.
  - The renewal cannot change a node's UUID or roles: the hub takes both from the link's
    certificate.
  - A node and a hub of different builds keep their link: neither sends a kind the other did not
    name.
  - A node stopped during its writes links again with a matching key and certificate.
- Negative / trade-offs:
  - The hub link carries one message by which the node asks the hub for something, beside the
    hub's own reads and calls.
  - The welcome grows a field.
  - The certificate a renewal replaces stays valid until it expires, as nothing revokes it. It
    cannot renew, since the hub renews only the certificate it recorded last. A stolen key thus
    links until its certificate expires, or a link it opened before then ends, and gains no
    further certificate.
  - The hub keeps a second record per node, the certificate the latest replaced. An answer lost
    after the hub recorded the renewed certificate costs nothing: the node asks again with the
    same key and receives the same certificate, on the same link or the next one. The same holds
    for an answer the hub dropped past its deadline, a write that failed, and a clock that ran
    behind.
  - A certificate the hub's CA signs for a node by `imedge-hub ca sign` replaces the node's
    record. The node's certificate of the hub link then cannot renew, and the node must enroll
    again.
  - A hub restored without its record refuses every node's renewal for good, so each must
    enroll again.
  - A hub restored from a backup older than a node's last renewal holds the certificate that
    renewal replaced as the node's latest, while the node presents the renewed one. It refuses
    that node for good, and the node must enroll again.
  - The node's new key waits on its disk as the pending key until a renewal keeps a certificate
    of it, as the enrollment's does.
  - A node that stays unlinked past its certificate's expiry needs a new token.
- Follow-ups:
  - The glossary gains the term for the renewal.
  - The architecture overview gains the renewal in the adapters of the hub link and in the
    edge's composition.

## Enforcement

Tests cite this ADR with `Verifies:`.

- A contract test in `imedge-link` decodes the golden frames of the request, the answer, a
  refusal, and a refusal for good. It also decodes the welcome and the hello that name the kind
  15.
- A test of the use case asserts that a renewal keeps the link's UUID and roles. It asserts
  that the use case refuses a request of another UUID and a link without the role peer. It
  asserts that the use case refuses a link whose certificate is not the CA's latest for good. It
  asserts that the replaced certificate with the latest one's key receives it again.
- A test of the use case asserts that two renewals of one certificate at once issue one
  certificate.
- A test of the use case covers a link that renewed. It asserts that the use case issues nothing
  there, serves the latest certificate again, and refuses anything else until the next link.
- A test of the CA asserts that it records only while it holds the lock of the record. It also
  asserts that the CA reads a certificate's standing only under the shared lock.
- A test of the hub's backup asserts that it copies the record only under the shared lock.
- Tests of the enrollment cover a repeat, and a run that lost the token to another run of the
  same node. They assert that each records the certificate the node holds.
- A test of the hub's backup asserts that it carries the record, and a restore puts it back.
- Integration tests run the hub as a process. They assert:
  - an edge node renews over its hub link and receives a certificate of a new key with its UUID
    and roles;
  - the node ends its link once and links again at once;
  - the node links again with the renewed certificate once the old one expired;
  - the hub refuses a request of another UUID, and issues nothing;
  - the hub answers the replaced certificate with the latest one's key with the latest
    certificate again, and issues nothing;
  - the hub refuses the replaced certificate with another key for good, and issues nothing;
  - a link that received the latest certificate again counts as renewed;
  - on such a link, a request of a new key is refused until the next link, not for good;
  - a node whose renewal failed after the hub issued receives the same certificate on its next
    link, and links with it;
  - a node that asks again on the same link with the same key receives the same certificate;
  - on that link, a request of another key is refused until the next link, not for good;
  - the hub drops a request past its deadline, and issues nothing;
  - the hub issues the roles of the link's certificate, whatever roles the request names;
  - the hub issues one certificate per link;
  - the hub refuses a link whose certificate lacks the role peer, at its hello.
- Tests of the edge's program assert:
  - a failed renewal leaves the files as they were, and the node renews again on its next link
    with the same key;
  - a refusal for good ends the renewal, and the node logs once that it must enroll again;
  - the node keeps no certificate of another CA, other roles or key, not valid yet, or not
    outlasting the current one;
  - the renewed key has the mode 0600;
  - a node whose hub does not name the renewal warns once per link;
  - a node whose certificate has expired renews nothing and logs that it must enroll again;
  - a pending key that holds the certificate's key is taken up at the start, and another is not.
