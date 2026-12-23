# API-hub-link-protocol: The Rust hub and Rust edge nodes speak a versioned protocol of their own over the hub link

- **Status:** 🟢 accepted
- **Date:** 2026-12-07
- **Deciders:** Project maintainer
- **Applies to:** the hub link between the Rust hub and Rust edge nodes, its crate `imedge-link`, the adapters `imedge-adapter-hub-link` and `imedge-adapter-node-link`, the registration of nodes in `hub_link.rs` and `Renewal` in `enrollment.rs` of `imedge-app`, `renewal.rs` of `imedge-node`, and the hub settings of the node configuration

## Context

[API-mixed-operation-compatible §9](API-mixed-operation-compatible.md) lets step 2 replace the
protocol between hub and nodes, and leaves the protocol between a Rust hub and Rust nodes out of
scope. So does [ARC-php-schema-in-shared-crate](ARC-php-schema-in-shared-crate.md). In step 2 the
hub became Rust, for installations whose edge nodes all run Rust. The Rust hub speaks a protocol
of its own with them, not the protocol of the PHP project, with a clean architecture and an
interface of its own.

What the PHP protocol brings and the hub link must not carry over:

- netstring-framed JSON-RPC with the PHP hub's method names, routing messages, and peer types;
- change stream entries in the PHP hub's tables, columns, and checksums, at positions in the form
  of Redis stream IDs;
- SNMP credentials as plain JSON rows over the link;
- routing over several hops without a hop count, where a node checks the roles of the last relay,
  not of the caller;
- a list of peers in place of a role for the methods that change a metric store or send a
  credential.

What flows between the hub and an edge node:

- **Registration.** The hub registers a node by UUID and name (clause 6).
- **Change streams.** The hub follows each node's change stream from a stored position and writes
  it into the central database. An edge node buffers 72 hours of changes while its hub is
  unreachable (Q-6). The hub stores 1,000 changes per second for 100 edge nodes (Q-6).
- **Configuration.** The hub hands each edge node only the targets and credentials of its
  assignment and tenant (G-9). Credentials never appear in logs, are never stored in plain text on
  an edge node, and travel only to the node of their assignment (Q-4).
- **Calls of the hub to a node.** Icinga Web 2 calls the hub's local socket, and the hub passes a
  call that names an edge node or one of its metric stores on to that node. The REST interface
  ([API-versioned-rest-management](API-versioned-rest-management.md)) reads measurements, graphs,
  and discovery results of edge nodes through the hub.
- **Traps.** An edge node forwards the traps it receives to the hub it follows and holds them while
  that hub is unreachable (G-10).
- **Health.** The hub sees whether a node is connected, which version it runs, and how full its
  buffers are.
- **Renewal.** An edge node renews its certificate of the hub's CA over its hub link once two
  thirds of its validity have passed
  ([SEC-tokens-name-node-until-switch §9](SEC-tokens-name-node-until-switch.md)). Its request
  carries a PKCS #10 request of a new key with the UUID of the link. The renewal message kind
  requires the role peer, and the hub issues the renewed certificate with the roles of the
  current one.

Why the PHP mesh has hops, and why the hub link needs none. G-6 asks a Rust node to route over two
hops in a mesh of PHP nodes; that goal belongs to step 1. In the PHP mesh, Icinga Web 2 reaches an
edge node through its local node and the hub, and a node routes to its worker processes and metric
stores as further nodes. In step 2 the hub serves the local socket itself and links to every edge
node directly. A Rust edge node never reaches its own hub through another peer (`[mesh.peers]` in
[`ARCHITECTURE.md`](../ARCHITECTURE.md)). Metric stores are named in a call, not routed to. The PHP
hub accepts connections from its nodes; edge nodes open their links outward, often from behind NAT
or a firewall.

In MySQL mode the Rust hub reads the configuration of its edge nodes from the PHP hub's database,
which Icinga Web 2 writes, and compares each linked node's assignment with it periodically. A node
whose row of `datanode` is deleted while it is linked gets no new assignment. Left linked, it would
keep the targets and credentials of its last assignment until its link ended. Registered anew on
its next hello, it would defeat the deletion.

Forces of the other ADRs and of the specification:

- [SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md): mTLS both ways, the node UUID
  in the certificate, a role per RPC namespace checked before the call.
- [SEC-no-system-libraries](SEC-no-system-libraries.md) and Q-2: only `ring` and `libsqlite3-sys`
  compile C, and `ring` is the only crypto provider of rustls.
- [ARC-roles-and-protocol-crates §3](ARC-roles-and-protocol-crates.md) and
  [ARC-roles-and-protocol-crates §5](ARC-roles-and-protocol-crates.md): ports in the
  application crate, no adapter depends on another, so code two adapters share lives in a crate
  that is not an adapter, as `imedge-wire` does.
- [ARC-roles-and-protocol-crates §10](ARC-roles-and-protocol-crates.md): neither composition crate
  depends on the other or on an adapter only the other role wires.
- [OPS-one-crate-per-port §8](OPS-one-crate-per-port.md): peer links use `tokio-rustls`
  and a netstring codec on `tokio-util`.
  [OPS-one-crate-per-port](OPS-one-crate-per-port.md) chooses the crates of the hub link.
- [DAT-embedded-store-replaces-redis](DAT-embedded-store-replaces-redis.md): the change stream lives
  in redb, written in one transaction with the records.
- [DAT-metrics-local-sensor-value-travels §4](DAT-metrics-local-sensor-value-travels.md) keeps
  every measurement off the hub link in what a node sends unasked, but the sensor's current value
  of [DAT-metrics-local-sensor-value-travels §7](DAT-metrics-local-sensor-value-travels.md).
  [DAT-metrics-local-sensor-value-travels §5](DAT-metrics-local-sensor-value-travels.md) lets
  queries of measurements reach the storing node over the mesh or over the hub link.
- [OPS-edges-switch-one-by-one](OPS-edges-switch-one-by-one.md) switches edge nodes one at a time
  after a shadow operation. The Rust hub runs beside the PHP hub in shadow operation as well.
  During it, Icinga Web 2 writes only the PHP hub's database, and an edge node is linked to both
  hubs.
- Q-3: a peer is accepted only with a certificate of a trusted CA that carries the expected node
  identity. A renewal must not give a node another UUID or another role.
- The threats: an attacker on the network between nodes, bounded by mTLS. The renewal travels
  inside the hub link's mTLS, whose certificate names the node.
- An edge node and its hub link stay up without an operator. A certificate that expires while the
  node is linked cuts it off until an operator enrolls it again.
- A node keeps its key and certificate in two files. No rename replaces two files at once.
- [SEC-hub-ca-one-online-key §22](SEC-hub-ca-one-online-key.md) renews the hub's own certificate
  in the same pattern, without a hub link.

The questions this ADR answers:

- whether the PHP-hub adapter splits;
- how credentials are protected in transit beyond mTLS;
- whether a call is authorised at its origin;
- whether an edge node in shadow operation speaks two protocols at once;
- what the hub does with a node deleted while it is linked;
- how a node renews its certificate without an operator.

## Decision

We will link the Rust hub and each Rust edge node by a hub link of their own, in versioned
Protocol Buffers messages over mTLS, over which an edge node also asks the hub to renew its
certificate of the hub's CA.

**The link**

1. **Topology.**
   - Each edge node must open one hub link to each hub its configuration names, and reconnect it.
   - The hub must not open a hub link, and it must not pass a message from one node on to another.
   - An edge node must not pass any message on to another node.
   - The hub link must carry messages in both directions over the one connection.
   - Only the hub may call an operation over it; the edge node answers (clause 10).
2. **Transport.**
   - The hub link must run TLS 1.3 over TCP through `tokio-rustls` on `ring`.
   - Both sides must present node certificates and verify them through the verifier of
     `imedge-adapter-pki`.
   - Both sides must announce the ALPN protocol `imedge-link/1` and refuse a handshake without it.
   - The hub link must not accept the transition mode of
     [SEC-mtls-node-identity-roles §5](SEC-mtls-node-identity-roles.md).
   - The edge node must refuse a hub whose certificate does not carry the UUID its configuration
     names for that hub.
3. **Framing.**
   - Each frame must be a 4-byte big-endian length followed by one encoded message.
   - The receiver must refuse a frame longer than 64 MiB once its length arrives, and end the link.
   - A side must end the link when more than 64 MiB of its own messages wait for the peer.
4. **Encoding.**
   - Every message must be a Protocol Buffers message of the package `imedge.link.v1`.
   - The schema must live in `.proto` files of the crate `imedge-link`.
   - The build must generate the Rust code with `prost` and compile the schema with `protox`, so
     that no build needs `protoc`.
   - Every request must carry an id, and its response must carry the same id.
   - Every request must carry a deadline as a duration, never as a point in time.
   - The receiver must count the deadline from the arrival of the request, and must drop a request
     past it. The clocks of the two sides thus need not agree.
5. **Versions.**
   - The first messages must be a hello from the edge node and an answer from the hub.
   - The hello must name every major version the node speaks, and the hub must choose the highest
     one both speak.
   - Within a major version, a change must only add fields and message kinds.
   - A change must never renumber, retype, or reuse a field number, and must reserve a removed one.
   - A receiver must ignore a field it does not know.
   - A sender must use a new message kind only when the peer announced it in its hello.
   - A breaking change must start a new package, `imedge.link.v2` and so on.
   - The hub must speak the previous major version until no edge node it serves needs it.

**The node's place at the hub**

6. **Registration.**
   - The hello must carry the node UUID, the name, the program version, and the node's sealing key.
   - The hub must refuse a hello whose node UUID differs from the UUID of the certificate.
   - The hub must register the node by UUID and name, as the PHP hub does
     (`schema/php-hub/mesh-protocol.md`, `schema/php-hub/central-schema.md`, table `datanode`):
     - The hub must keep the record of a known UUID as it is.
     - The hub must skip a node whose name holds `/`.
     - The hub must refuse a name another node holds, compared without regard to case.
7. **A node deleted while linked.**
   - The hub must close the link of a node the central inventory no longer knows. It finds this
     when it reads the node's assignment:
     - The hub must refuse each hello of such a node as one of an unknown node. The refusal holds
       while the central inventory does not know the node.
     - The hub must register the node by the rules of clause 6 once the central inventory knows it
       again.
     - The hub must keep these nodes in memory only. After a restart of the hub, such a node
       registers anew.
     - The hub must not close the link of a node whose hello names no assignment. The hub reads no
       assignment for that node.

**What the link carries**

8. **Streams.**
   - An edge node must offer its change stream over the hub link to every hub it links to.
   - An edge node must offer its trap stream only to the hub it follows (clause 17).
   - An edge node must answer a read of its trap stream by a hub it does not follow with a defined
     refusal.
   - The hub must read each stream by asking for the entries after a position, with a bound in
     entries and in bytes.
   - The node must answer at once when entries follow, else when one arrives or after at most 30
     seconds.
   - An answer must hold at most 16 MiB of entries and at least one entry when one follows.
   - The position the hub asks from must count as the hub's acknowledgement of every entry up to it.
   - An acknowledged position must be durable at the hub. The hub must ask from a position of the
     change stream only once it has committed every entry up to it durably.
   - The node must keep every change stream entry above the position the followed hub
     acknowledged, until that hub acknowledges it.
   - The node must keep at least 72 hours of change stream entries while the followed hub is
     unreachable (Q-6).
   - The limit of the node's state store bounds what it keeps. At that limit the node must trim
     its oldest entries and log the trim. A read below them receives the defined error.
   - The node must keep a change stream entry that only a hub it does not follow still needs for
     at most 72 hours. A stopped shadow hub thus cannot grow the store without bound.
   - The PHP hub's floor is the one exception to that cap. Until the operator accepts the Rust hub,
     the node must keep every entry above the position the PHP hub stored (clause 18). Only the
     limit of the state store bounds that floor.
   - The trap stream must follow a retention rule of its own, in place of the rules above for the
     change stream:
     - The node must keep at most the number of traps per target its configuration names, 1,000
       by default.
     - The node must keep no trap older than 72 hours.
     - The node must drop a trap past either bound, whether a hub acknowledged it or not.
   - The node UUID and the position of a trap must identify the trap stably. The hub must send
     that identifier with each trap it forwards, so that a receiver can drop a duplicate.
   - The node must answer a position below what it keeps with a defined error that names its
     oldest kept position.
   - A position must be a pair of unsigned integers, milliseconds and sequence, never a text.
   - A change stream entry must carry the action, the record type, the key, the fields, and the
     checksum of an inventory record.
   - A change stream entry must name them in the words of the domain.
   - A change stream entry may carry the current sensor value only as
     [DAT-metrics-local-sensor-value-travels §7](DAT-metrics-local-sensor-value-travels.md) allows.
9. **Configuration.**
   - The hub must send each edge node its whole assignment: its targets and its credentials, with
     a generation number.
   - The hub must send it after the hello and after every change of the assignment.
   - The node must apply an assignment at once and in full, and acknowledge its generation.
   - The hub must seal each secret of a credential to the receiving node with HPKE (RFC 9180).
   - HPKE must use DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, and AES-256-GCM.
   - The HPKE info must bind the node UUID, and the associated data must bind the credential UUID
     and the generation.
   - The node must generate a new sealing key for each hello and hold it in memory only.
   - The node must hold its sealing key apart from its TLS key, and must open a sealed secret only
     in memory.
   - The hub must send a credential only to a node of the credential's tenant and assignment.
10. **Calls.**
    - The hub must call an edge node only with the operations of the node's management port.
    - The hub must authorise the origin of a call before it sends the call over the hub link.
    - The origin is the hub itself, the local socket, or a REST token.
    - Every call must carry its origin: its kind, its tenant, and an identifier without a secret.
    - The node must refuse a call whose origin tenant is not the node's tenant, unless the origin
      is the hub itself or the local socket.
    - Each message kind must declare the certificate role it requires, and the receiver must check
      the role before it handles the message.
    - An operation that changes a metric store or sends a credential must require the control role.
    - The hub must accept from an edge node only the hello, stream answers, acknowledgements,
      responses, and health reports.
11. **Health.**
    - Each side must send a ping after 15 seconds without a frame, and end the link after 45
      seconds without one.
    - The node must report its version, the fill of its buffers, and the state of its metric stores
      when the hub asks.

**The renewal of a node's certificate**

12. **Message kinds of the renewal.**
    - The request `RenewCertificate` must be the message kind 15 of the frame of `imedge.link.v1`.
      It must carry an id, a deadline, and a PKCS #10 request as a PEM document.
    - The answer `CertificateRenewed` must be the message kind 16 of `imedge.link.v1`. It must
      carry the request's id, and either the renewed certificate or why the hub refused.
    - The answer must say whether the hub refused for good, in a field `enroll_again`.
    - The renewal must require the role peer (clause 10).
13. **Announcement of the renewal.**
    - The welcome must name the message kinds beyond the first release that the hub takes from a
      node, in a field `kinds`.
    - A node must name the kind 15 in its hello where it renews over the link.
    - A node must send a request only where the hub's welcome names the kind 15.
    - The hub must send an answer only where the node's hello names the kind 15.
    - The hub must accept the request from an edge node beside the messages clause 10 names.
    - The hub must call no operation of the node through the renewal (clause 1).
14. **The hub's side of the renewal.**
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
      nothing for it (clause 4).
    - The hub must answer a request that does not hold with a refusal, and keep the link.
15. **The node's side of the renewal.**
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

**The crates and the operation**

16. **Shape.**
    - The application crate must hold the ports and the types the hub link carries, in the words of
      the domain.
    - The crate `imedge-link` must hold the schema, the generated code, the framing, and the
      version rules, and must perform no I/O.
    - The adapter `imedge-adapter-hub-link` must implement the edge node's side, and only the
      composition crate of the edge must wire it.
    - The adapter `imedge-adapter-node-link` must implement the hub's side, and only the
      composition crate of the hub must wire it.
    - The crate `imedge-link` and both adapters must not depend on `imedge-wire` or on
      `imedge-adapter-php-hub`.
    - None of the three crates may name any of these:
      - a table or a column of the PHP hub's schema;
      - a method only the PHP hub calls;
      - a routing message or a peer type of the PHP mesh;
      - a position in the form of a Redis stream ID.
17. **Shadow operation and the followed hub.**
    - An edge node in shadow operation must keep its peer link to the PHP hub and open a hub link
      to the Rust hub.
    - The node configuration may name the followed hub by its node UUID.
    - Without that setting, the followed hub must be the PHP hub while a peer link to it is
      configured.
    - Without that setting and without such a peer link, the followed hub must be the hub of the
      hub link.
    - During shadow operation the followed hub must be the PHP hub.
    - The node must apply the assignment of the followed hub and only compare the other one.
    - The node must refuse a call of a hub it does not follow that changes a metric store or
      sends a credential.
    - Each hub must read the change stream from its own position.
    - A Rust hub in shadow operation must write nothing to the production Icinga API. It reads no
      trap stream, since the edge node offers that stream only to the hub it follows.
    - A Rust hub in shadow operation must not consume the PHP hub's performance data spool, and
      must not write the PHP hub's RRD files.
    - The edge's program must offer a command that names the followed hub, such as
      `imedge hub follow <hub-uuid>`.
    - That command must write the followed hub into the node configuration. The node must take it
      into effect without losing a stream entry.
    - Before it names the PHP hub, the command must compare the node's oldest kept position with
      the position the PHP hub stored. It must refuse, naming both positions, when an entry above
      the PHP hub's position is gone.
    - The runbook of the switch must run that command on every edge host at the switch and at a
      rollback.
    - The hub's switch command and its rollback script must not reach an edge host.
18. **The PHP-hub adapter and the acceptance.**
    - `imedge-adapter-php-hub` must not split.
    - Moving its translation into a shared crate is not a split in the sense of this clause.
      [ARC-php-schema-in-shared-crate §2](ARC-php-schema-in-shared-crate.md) decides that move.
    - The Rust hub must not wire it.
    - The node configuration must say whether the operator has accepted the Rust hub.
    - The edge's program must offer a command that records the acceptance in the node
      configuration, such as `imedge hub accept`.
    - That command must refuse while the followed hub is the PHP hub.
    - The runbook of the switch must run that command on every edge host at the acceptance.
    - The runbook must bound the time between the switch and the acceptance:
      - its default bound must be 7 days;
      - for a node whose state store would reach its limit sooner, at the fill its health report
        shows, the bound must be shorter.
    - Until the operator has accepted it, the edge node must keep these, so that a rollback finds
      them:
      - the peer link to the PHP hub, configured;
      - the transition mode for the PHP hub's own certificate, which carries no UUID and no roles
        ([SEC-mtls-node-identity-roles §5](SEC-mtls-node-identity-roles.md),
        [SEC-mtls-node-identity-roles §6](SEC-mtls-node-identity-roles.md));
      - the position the PHP hub stored, as a floor of its retention, as for the followed hub
        (clause 8).
    - Once the operator has accepted the Rust hub, the edge node must leave out the PHP-hub adapter,
      its peer link, and the PHP hub's floor.

**Out of scope:**

- where the hub's MySQL adapter takes the translation of records into the PHP hub's tables from,
  and how that adapter computes the PHP hub's checksums, which
  [ARC-php-schema-in-shared-crate §2](ARC-php-schema-in-shared-crate.md) and
  [ARC-php-schema-in-shared-crate §7](ARC-php-schema-in-shared-crate.md) decide;
- the key of the credentials at rest on the hub, and how an edge node keeps credentials across a
  restart while its hub is unreachable;
- the channel of enrollment and the custody of the CA key;
- a relay between an edge node and its hub that forwards TCP without ending TLS;
- the local socket on an all-in-one host;
- deltas of an assignment in place of the whole one, which a later minor version may add;
- the validity of a node certificate and when a renewal is due, which
  [SEC-tokens-name-node-until-switch §9](SEC-tokens-name-node-until-switch.md) decides;
- the renewal of the hub's own certificate, which
  [SEC-hub-ca-one-online-key §22](SEC-hub-ca-one-online-key.md) decides;
- a change of a node's roles or tenant at a renewal;
- revocation of the certificate a renewal replaces.

## Latitude

- The values of the deadlines, the ping interval, the wait of a stream read, and the bound in
  entries of a stream answer, within the limits above. They need no ADR.
- The layout of the `.proto` files and the names of their messages. They need no ADR.
- The TCP port the hub listens on. It needs no ADR.
- The deadline of a renewal's request and the delay after a failed renewal. They need no ADR.
- The texts of a refusal of a renewal. They need no ADR.

## Alternatives considered

- **Register every node the hub does not know on its hello, and leave a deleted node linked with
  its last assignment.** The first statement of this protocol chose it. The node goes on polling
  the targets and holding the credentials the operator removed it from, and a deleted node would
  register anew at once, which defeats the deletion.
- **Send a deleted node an empty assignment and keep its link.** The node stops polling, but it
  stays linked as a node the central inventory does not know, and its change stream still flows
  into the hub. A node with no record has no place in the hub's stores.
- **Keep the dropped nodes durably, in the hub's state directory or the central database.** A
  dropped node would stay refused across a restart. The MySQL mode writes no table of its own into
  the PHP hub's schema, and a file of the hub would need its own lifecycle and a way to undo it.
  Kept in memory, a restart is the operator's way to admit the node again.
- **Refuse every node the central inventory does not know.** It would end the registration on the
  hello, which the PHP hub does and the mixed operation relies on.
- **Keep the PHP-hub protocol in step 2.** It keeps the netstring JSON-RPC, the hub's method names,
  the tables in every change stream entry, and the Redis-form positions. It keeps plain
  credentials on the wire and the authorisation at the last relay. The specification rules it
  out.
- **gRPC with `tonic` over HTTP/2.** `tonic` 0.14 offers the feature `tls-ring` and `prost`
  messages, and HTTP/2 brings streams with flow control. But a gRPC client calls a server, and the
  edge node opens the connection from behind NAT. The hub's calls to the node would need a reverse
  tunnel over a bidirectional stream, as `grpctunnel` builds for Go. That tunnel is a protocol of
  requests and responses of its own inside gRPC. It adds `hyper`, `h2`, and `tower` for little
  gain.
- **QUIC with `quinn`.** `quinn` 0.11 runs on rustls with `ring` by default. Either side opens
  streams on one connection, with flow control per stream and no head-of-line blocking. But it
  runs over UDP, so every edge site needs a new firewall rule and a path without UDP-hostile
  middleboxes. The load of 100 nodes and 1,000 changes per second does not need it.
- **Netstring framing and JSON, as the peer link.** It reuses `BoundedNetstringCodec` and the
  habits of `imedge-wire`. But JSON has no schema to hold compatibility to, carries sealed secrets
  only as base64, and invites the PHP forms back. A length prefix is the plainer frame for binary
  messages.
- **CBOR (`ciborium`, `minicbor`) or `postcard` through serde.** Compact and pure Rust. Their
  compatibility rules come from serde attributes, not from a schema a test can compare release by
  release. `postcard` is not self-describing, so an added field breaks an older reader.
- **`bincode`.** Its development ceased in 2025; RUSTSEC-2025-0141 marks it unmaintained.
- **Multi-hop relaying over Rust nodes.** It would keep the shape of the PHP mesh. It needs the
  caller's identity carried and verified end to end, a hop count, and loop bounds, as the PHP-hub
  adapter needs. No goal of step 2 asks for it. A relay that forwards TCP and keeps TLS end to end
  serves a segmented network without any of that.
- **Authorise at the last relay, with a list of peers.** The stopgap of step 1. Without relays the
  hub is the origin's only gate, so the check belongs there.
- **Credentials protected by mTLS alone.** Simpler. But a credential would then be plain text in
  every buffer, log, and frame dump of both sides, and nothing would bind it to one node. Sealing
  makes a misrouted credential useless to another node.
- **Seal to the node's TLS key.** One key less. It uses a signing key for key agreement, and it
  ties the sealed credentials to a certificate that is renewed on its own schedule.
- **A sealing key kept on disk across restarts.** The node keeps credentials in memory alone, so a
  restart loses them anyway, and the hub sends the whole assignment after every hello. A key on
  disk would add a secret at rest and protect nothing more. A key per hello holds no secret beyond
  the process, and a leaked key opens only the assignments of one connection.
- **Push the streams with credits instead of reading them.** It saves the round trip of a read.
  The read with a wait keeps the acknowledgement in the request, as the PHP hub's ingest does, and
  lets the hub's writer set the pace.
- **Tunnel the compat RPC's JSON-RPC to the edge node.** It needs no typed operations. It carries
  the PHP method names into the new protocol, and the node would authorise by method names of
  Icinga Web 2. The compat RPC already calls only the management port
  ([API-icinga-via-compat-adapter §3](API-icinga-via-compat-adapter.md)).
- **One adapter crate for both sides.** Fewer crates, but both composition crates would depend on
  it, against [ARC-roles-and-protocol-crates §10](ARC-roles-and-protocol-crates.md).
- **Split the PHP-hub adapter.** The split pays only where a Rust hub keeps the PHP mesh. Here it
  keeps none, so the whole adapter leaves an edge node with the PHP hub.
- **The hub calls the node to renew.** The hub sees the link's certificate and could ask the node
  for a request once it is due. It fits clause 1 without an exception. The node's clock and files
  then follow the hub's call. A node linked to a hub of an older build would never renew, and
  [SEC-tokens-name-node-until-switch §9](SEC-tokens-name-node-until-switch.md) makes the node the
  one that renews.
- **Renewal on a connection of its own under `imedge-enroll/1`, authenticated by the current
  certificate.** It keeps the hub link as it is. The enrollment's listener requests no client
  certificate, so it would need a second open path to tell a renewal apart, against
  [SEC-tokens-name-node-until-switch §1](SEC-tokens-name-node-until-switch.md).
- **The node announces the renewal in its hello, the hub nothing.** No field in the welcome. A
  node would send its request to a hub of an older build too. That hub ignores a kind it does not
  know, so the node waits for an answer that never comes, on every link.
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
- **The node keeps its key at renewal.**
  [SEC-tokens-name-node-until-switch §9](SEC-tokens-name-node-until-switch.md) asks for a new key:
  a new key limits what a stolen key is worth.

## Sources / Prior art

- The specification, [`SPECIFICATION.md`](../SPECIFICATION.md), *Strategy* and *Constraints*:
  step 2 and the protocol of the Rust hub.
- The PHP mesh protocol, `schema/php-hub/mesh-protocol.md`, and the PHP-hub adapter described in
  [`ARCHITECTURE.md`](../ARCHITECTURE.md).
- The rules of Protocol Buffers for changing a message:
  [updating a message type](https://protobuf.dev/programming-guides/proto3/#updating).
- [`prost` 0.14](https://docs.rs/crate/prost/latest): `prost-build` needs `protoc` unless another
  compiler hands it the descriptors.
- [`protox` 0.10](https://docs.rs/crate/protox/latest): a protobuf compiler in Rust for
  `prost-build`.
- [`tonic` 0.14 features](https://docs.rs/crate/tonic/latest/features): `tls-ring` and
  `tls-aws-lc`, neither on by default.
- [`grpctunnel`](https://github.com/jhump/grpctunnel): reverse tunnels for gRPC over a
  client-opened connection.
- [`quinn` 0.11 features](https://docs.rs/crate/quinn/latest/features): `rustls-ring` by default.
- [RFC 9180, Hybrid Public Key Encryption](https://www.rfc-editor.org/rfc/rfc9180).
- [`hpke` 0.15](https://docs.rs/crate/hpke/latest): RFC 9180 in pure Rust on RustCrypto crates,
  P-256 by the feature `nistp`, AES-GCM by the feature `aes`; no paid audit.
- [RFC 7301, TLS ALPN](https://www.rfc-editor.org/rfc/rfc7301).
- The length-delimited codec of `tokio-util`:
  [`length_delimited`](https://docs.rs/tokio-util/latest/tokio_util/codec/length_delimited/).
- [RUSTSEC-2025-0141](https://rustsec.org/advisories/RUSTSEC-2025-0141): `bincode` unmaintained.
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
  - The hub link names nothing of the PHP project, so the PHP-hub adapter leaves with the PHP hub.
  - G-9 and Q-4 hold on the wire: a credential travels sealed to one node, and a frame dump shows
    no secret.
  - Without relays, a call is authorised once at its origin on the hub. The relay problem of the
    PHP mesh and the list of peers of the store methods have no counterpart on the hub link.
  - The schema is a contract a test compares release by release, so hub and edge nodes update
    apart.
  - Q-6 holds by construction: a frame and the own queue stay within 64 MiB, and no message is
    passed on.
  - The hub's writer sets the pace of every stream, so 100 nodes cannot flood it.
  - A node deleted while linked loses its link, so it polls no target and holds no credential the
    operator removed it from.
  - A linked node keeps its certificate without an operator.
  - The renewal cannot change a node's UUID or roles: the hub takes both from the link's
    certificate.
  - A node and a hub of different builds keep their link: neither sends a kind the other did not
    name.
  - A node stopped during its writes links again with a matching key and certificate.
- Negative / trade-offs:
  - The management port must offer a typed operation for every call Icinga Web 2 sends to an edge
    node. The step 1 port `PeerLinks` passes JSON text unread and does not serve the hub link.
  - An edge node in shadow operation holds two links, two certificates, and two stream readers.
    A shadow hub holds the stream's floor down for at most 72 hours.
  - Until the operator accepts the Rust hub, an edge node keeps the PHP hub's floor and its peer
    link, so its store holds the entries a rollback needs. The runbook bounds that time, and the
    limit of the state store bounds what the floor can hold.
  - The switch, a rollback, and the acceptance each need a command on every edge host, since the
    hub's commands do not reach them.
  - The hub acknowledges only durable positions, so each ingest commit waits for a sync.
  - New crates: `prost`, `protox`, and `hpke`. `hpke` has had no paid audit.
  - A Rust edge node needs a certificate with UUID and roles from the hub's CA before it joins the
    Rust hub, so the hub's CA comes before shadow operation with real edge nodes.
  - A segmented network that reaches the hub through a PHP node needs a TCP relay or a firewall
    rule.
  - The 4-byte length prefix differs from the netstring of
    [OPS-one-crate-per-port §8](OPS-one-crate-per-port.md), which names the peer link of
    the PHP mesh.
  - A dropped node registers anew after a restart of the hub, since the hub keeps no durable
    record of the drop.
  - A node whose hello names no assignment stays linked after its record is deleted.
  - The link of a deleted node closes only once the hub reads the node's assignment: at the next
    change or periodic comparison, and not while the node has not acknowledged the assignment
    sent last.
  - The hub link carries one message by which the node asks the hub for something, beside the
    hub's own reads and calls.
  - The welcome carries a field of the kinds the hub takes.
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
  - How an edge node keeps credentials across a restart while its hub is down.
  - A relay that forwards TCP for segmented networks, if an operator needs one.

## Enforcement

Tests cite this ADR with `Verifies:`.

- A contract test in `imedge-link` compares the compiled schema with the descriptor set of every
  released version. It fails on a renumbered, retyped, or reused field, and on a removed field
  or message kind within a major version.
- A contract test in `imedge-link` decodes the golden frames of every released version and
  encodes them back unchanged.
- A test in `imedge-link` refuses a frame over 64 MiB once its length arrives.
- A contract test in `imedge-link` decodes the golden frames of the renewal's request, its
  answer, a refusal, and a refusal for good. It also decodes the welcome and the hello that name
  the kind 15.
- An architecture test fails when `imedge-link` or either adapter depends on `imedge-wire` or on
  `imedge-adapter-php-hub`. It also fails when the source of one of them names any of these:
  - a table of the schema description;
  - a method only the PHP hub calls;
  - a routing message or a peer type of the PHP mesh;
  - a position in the form of a Redis stream ID.
- The dependency test of [ARC-roles-and-protocol-crates](ARC-roles-and-protocol-crates.md) fails
  when a composition crate wires the adapter of the other role.
- Integration tests run a hub and an edge node over TCP with the CA of tests. They assert:
  - a handshake without the ALPN protocol, without a node UUID, or with another hub's UUID fails;
  - a hello whose node UUID differs from the certificate's is refused;
  - after a restart of either side, the hub resumes both streams without a loss, and its stores
    hold no entry twice;
  - a read below the kept entries returns the defined error;
  - a sealed credential does not open at another node, and no frame holds a secret in plain text;
  - a node receives only the targets and credentials of its assignment and tenant;
  - a call with an origin of another tenant is refused;
  - a call that changes a metric store is refused to a hub certificate without the control role;
  - a message the hub does not accept from a node is refused;
  - a node in shadow operation applies the assignment of the followed hub, and only that one;
  - after the command names the Rust hub, the node applies the Rust hub's assignment;
  - after the command names the PHP hub again, the node applies the PHP hub's assignment;
  - after that, the node refuses the Rust hub's calls that send a credential or change a metric
    store;
  - the command loses no stream entry when it changes the followed hub;
  - the command refuses to name the PHP hub, naming both positions, when an entry above the PHP
    hub's position is gone;
  - the command of the acceptance refuses while the followed hub is the PHP hub;
  - after the command of the acceptance, the node drops its peer link to the PHP hub and the PHP
    hub's floor;
  - a request whose deadline passed on the receiver's clock is dropped, whatever the sender's clock
    says;
  - each hello carries a new sealing key, and a secret sealed to the key of an earlier hello does
    not open;
  - a node keeps the entries above the floor of the followed hub;
  - a node drops after 72 hours the entries that only a hub it does not follow needs;
  - before the acceptance, a node keeps the PHP hub's floor beyond 72 hours, its peer link, and
    the transition mode for its certificate;
  - a node drops a trap past its bound per target or past 72 hours, acknowledged or not;
  - a hub the node does not follow gets the defined refusal when it asks for the trap stream;
  - without the setting of the followed hub, a node follows the PHP hub of its peer link;
  - without that setting and that peer link, a node follows the hub of its hub link;
  - a hub killed during ingest asks from no position above the entries it committed;
  - the hub closes the link of a node whose row of `datanode` is deleted while it is linked
    (`tests/mysql_configuration.rs` of `imedge-hub`);
  - the hub then refuses a new link of that node as unknown and registers no row for it;
  - another node links on, and the node links again once its row is back;
  - the hub refuses a dropped node until the central inventory knows it again (`hub_link.rs` of
    `imedge-app`);
  - a node never dropped registers as before.
- Tests of the renewal's use case assert:
  - a renewal keeps the link's UUID and roles;
  - the use case refuses a request of another UUID and a link without the role peer;
  - the use case refuses a link whose certificate is not the CA's latest for good;
  - the replaced certificate with the latest one's key receives the latest again;
  - two renewals of one certificate at once issue one certificate;
  - on a link that renewed, the use case issues nothing, serves the latest certificate again, and
    refuses anything else until the next link.
- A test of the CA asserts that it records only while it holds the lock of the record. It also
  asserts that the CA reads a certificate's standing only under the shared lock.
- A test of the hub's backup asserts that it copies the record only under the shared lock.
- Tests of the enrollment cover a repeat, and a run that lost the token to another run of the
  same node. They assert that each records the certificate the node holds.
- A test of the hub's backup asserts that it carries the record, and a restore puts it back.
- Integration tests of the renewal run the hub as a process. They assert:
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

The tests that cite this ADR stand in these files, under `crates/`:

- `imedge-link`: `src/lib.rs`, `tests/contract.rs`;
- `imedge-adapter-hub-link`: `src/lib.rs`, `src/renew.rs`;
- `imedge-adapter-node-link`: `src/lib.rs`, `src/calls.rs`;
- `imedge-app`: `src/calls.rs`, `src/distribution.rs`, `src/enrollment.rs`, `src/hub_link.rs`,
  `src/hub_stream.rs`, `src/ingest.rs`, `src/trap_forwarding.rs`;
- `imedge-domain`: `src/record.rs`;
- `imedge-adapter-admin`: `tests/admin.rs`;
- `imedge-adapter-compat`: `tests/hub.rs`, `tests/socket.rs`;
- `imedge-adapter-icinga`: `src/traps.rs`, `tests/icinga2.rs`;
- `imedge-adapter-php-hub`: `tests/links.rs`;
- `imedge-adapter-php-mysql`: `src/lib.rs`, `tests/configuration.rs`, `tests/streams.rs`;
- `imedge-adapter-pki`: `src/custody.rs`;
- `imedge-adapter-rest`: `tests/special.rs`;
- `imedge-adapter-rrd`: `tests/store.rs`;
- `imedge-adapter-sqlite`: `src/configuration.rs`, `tests/credentials.rs`, `tests/store.rs`,
  `tests/streams.rs`, `tests/traps.rs`;
- `imedge-adapter-store`: `tests/store.rs`, `tests/traps.rs`;
- `imedge-hub`: `src/composition.rs`, `src/config.rs`, and `tests/ca.rs`, `calls.rs`,
  `change_streams.rs`, `distribution.rs`, `enrollment.rs`, `hub_link.rs`, `import.rs`, `load.rs`,
  `local_socket.rs`, `mysql.rs`, `mysql_configuration.rs`, `mysql_streams.rs`, `renewal.rs`,
  `shadow.rs`, `switch.rs`, `traps.rs`;
- `imedge-hub-load`: `src/lib.rs`;
- `imedge-node`: `src/config.rs`, `src/hub_command.rs`, `src/hub_link.rs`, `src/hubs.rs`,
  `src/main.rs`, `src/no_follow.rs`, `src/renewal.rs`, and `tests/architecture.rs`, `enroll.rs`,
  `follow_and_accept.rs`, `hub_link_certificates.rs`, `renewal.rs`, `rust_hub_link.rs`,
  `shadow_streams.rs`, `traps.rs`, `two_cas.rs`;
- `imedge-contract-tests`: `rust-hub.py`, `shadow-hub.py`, `switch-hub.py`.
