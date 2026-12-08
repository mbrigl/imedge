# API-hub-link-drops-deleted-nodes: The Rust hub and Rust edge nodes speak a versioned protocol of their own, and the hub drops a node deleted while linked

- **Status:** 🟢 accepted
- **Date:** 2026-12-07
- **Deciders:** Project maintainer
- **Applies to:** the hub link between the Rust hub and Rust edge nodes, its shared crate `imedge-link`, the adapters `imedge-adapter-hub-link` and `imedge-adapter-node-link`, the registration of nodes in `hub_link.rs` of `imedge-app`, and the hub settings of the node configuration
- **Supersedes:** [API-hub-node-protocol](API-hub-node-protocol.md)

## Context

This ADR restates [API-hub-node-protocol](API-hub-node-protocol.md) and changes one clause of it,
clause 6, the registration. Every other clause, the latitude, the alternatives, the sources, and
the consequences stand as they were, apart from the additions this section names.

Ticket 18 of the hub has the Rust hub in MySQL mode read the configuration of its edge nodes from
the PHP hub's database, which Icinga Web 2 writes, and compare each linked node's assignment with
it periodically. Its review found a gap: a node whose row of `datanode` is deleted while it is
linked gets no new assignment. The hub logged once that it could not make one, and the node kept
the targets and credentials of its last assignment until its link ended. The maintainer decided
on 2026-12-07 that the hub closes the link of such a node and refuses its next link as an unknown
node (decisions 57 and 63 of the hub plan).

Clause 6 of API-hub-node-protocol has the hub register every node it does not know on its hello.
A deleted node would register anew at once, which defeats the deletion. An accepted ADR changes
only by supersession
([NUC-decisions-are-proposed-then-accepted §6](NUC-decisions-are-proposed-then-accepted.md)), so
this ADR restates the protocol with clause 6 amended.

The text below is that of API-hub-node-protocol, apart from clause 6, the alternatives, the
consequences, and the enforcement, which gain what the amendment needs.

### The context of API-hub-node-protocol

[API-mixed-operation-compatible §9](API-mixed-operation-compatible.md) lets step 2 replace the
protocol between hub and nodes, and leaves the protocol between a Rust hub and Rust nodes out of
scope. So does [ARC-php-hub-rows-in-adapter](ARC-php-hub-rows-in-adapter.md). The specification
now says that in step 2 the Rust hub "speaks a protocol of its own with them, not the protocol of
the PHP project". The maintainer decided on 2026-11-30 that this protocol has a clean architecture
and an interface of its own. The first path of a Rust edge node to the Rust hub needs this
protocol before it is built.

What the PHP protocol brings and the new one must not carry over:

- netstring-framed JSON-RPC with the PHP hub's method names, routing messages, and peer types;
- change stream entries in the PHP hub's tables, columns, and checksums, at positions in the form
  of Redis stream IDs;
- SNMP credentials as plain JSON rows over the link;
- routing over several hops without a hop count, where a node checks the roles of the last relay,
  not of the caller (`docs/backlog/forwarded-call-checked-against-the-relay.md`,
  `docs/backlog/store-changes-by-the-own-hub.md`);
- a list of peers in place of a role for the methods that change a metric store or send a
  credential.

What flows between the hub and an edge node in step 2:

- **Registration.** The hub registers a node by UUID and name, as clause 6 says.
- **Change streams.** The hub follows each node's change stream from a stored position and writes
  it into the central database. An edge node buffers 72 hours of changes while its hub is
  unreachable (Q-6). The hub stores 1,000 changes per second for 100 edge nodes (Q-6).
- **Configuration.** The hub hands each edge node only the targets and credentials of its
  assignment and tenant (G-9). Credentials never appear in logs, are never stored in plain text on
  an edge node, and travel only to the node of their assignment (Q-4).
- **Calls of the hub to a node.** Icinga Web 2 calls the hub's local socket, and the hub passes a
  call that names an edge node or one of its metric stores on to that node. Later, the REST
  interface ([API-versioned-rest-management](API-versioned-rest-management.md)) reads
  measurements, graphs, and discovery results of edge nodes through the hub.
- **Traps.** An edge node forwards the traps it receives to the hub it follows and holds them while
  that hub is unreachable (G-10).
- **Health.** The hub sees whether a node is connected, which version it runs, and how full its
  buffers are.

Why the PHP mesh has hops, and why the hub link needs none. G-6 asks a Rust node to route over two
hops in a mesh of PHP nodes; that goal belongs to step 1. In the PHP mesh, Icinga Web 2 reaches an
edge node through its local node and the hub, and a node routes to its worker processes and metric
stores as further nodes. In step 2 the hub serves the local socket itself and links to every edge
node directly. A Rust edge node already never reaches its own hub through another peer
(`[mesh.peers]` in [`ARCHITECTURE.md`](../ARCHITECTURE.md)). Metric stores are named in a call, not
routed to. The PHP hub accepts connections from its nodes; edge nodes open their links outward,
often from behind NAT or a firewall.

Forces of the other ADRs:

- [SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md): mTLS both ways, the node UUID
  in the certificate, a role per RPC namespace checked before the call.
- [SEC-no-system-libraries](SEC-no-system-libraries.md) and Q-2: only `ring` and `libsqlite3-sys`
  compile C, and `ring` is the only crypto provider of rustls.
- [ARC-hexagonal-ports-adapters](ARC-hexagonal-ports-adapters.md): ports in the application crate,
  no adapter depends on another, so code two adapters share lives in a crate that is not an
  adapter, as `imedge-wire` does today.
- [ARC-roles-by-composition §5](ARC-roles-by-composition.md): neither composition crate depends on
  the other or on an adapter only the other role wires.
- [OPS-crates-chosen-per-port §8](OPS-crates-chosen-per-port.md): peer links use `tokio-rustls`
  and a netstring codec on `tokio-util`.
- [DAT-embedded-store-replaces-redis](DAT-embedded-store-replaces-redis.md): the change stream lives
  in redb, written in one transaction with the records.
- [DAT-metrics-stay-local-sensor-excepted](DAT-metrics-stay-local-sensor-excepted.md): its clauses
  4 and 7 keep every measurement off the hub but the sensor value in the PHP hub's table. Its
  clause 5 lets queries of measurements reach the storing node through the mesh only. The pending
  ADR that lets the current sensor value travel over the hub link supersedes it there.
- [OPS-edges-switch-one-by-one](OPS-edges-switch-one-by-one.md) switches edge nodes one at a time
  after a shadow operation. In step 2 the Rust hub runs beside the PHP hub in shadow operation as
  well. During it, Icinga Web 2 writes only the PHP
  hub's database, and an edge node is linked to both hubs.

The questions this ADR answers:

- whether the PHP-hub adapter splits, a question the backlog held until clause 13 answered it;
- how credentials are protected in transit beyond mTLS;
- whether a call is authorised at its origin;
- whether an edge node in shadow operation speaks two protocols at once.

## Decision

We will link the Rust hub and each Rust edge node by a hub link of their own, in versioned
Protocol Buffers messages over mTLS.

1. **Topology.**
   - Each edge node must open one hub link to each hub its configuration names, and reconnect it.
   - The hub must not open a hub link, and it must not pass a message from one node on to another.
   - An edge node must not pass any message on to another node.
   - The hub link must carry messages in both directions over the one connection.
   - Only the hub may call an operation over it; the edge node answers (clause 9).
2. **Transport.**
   - The hub link must run TLS 1.3 over TCP through `tokio-rustls` on `ring`.
   - Both sides must present node certificates and verify them through the verifier of
     `imedge-adapter-pki`.
   - Both sides must announce the ALPN protocol `imedge-link/1` and refuse a handshake without it.
   - The hub link must not accept the transition mode of SEC-mtls-node-identity-roles §5.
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
6. **Registration.**
   - The hello must carry the node UUID, the name, the program version, and the node's sealing key.
   - The hub must refuse a hello whose node UUID differs from the UUID of the certificate.
   - The hub must register the node by UUID and name, as the PHP hub does
     (`schema/php-hub/mesh-protocol.md`, `schema/php-hub/central-schema.md`, table `datanode`):
     - The hub must keep the record of a known UUID as it is.
     - The hub must skip a node whose name holds `/`.
     - The hub must refuse a name another node holds, compared without regard to case.
   - The hub must close the link of a node the central inventory no longer knows. It finds this
     when it reads the node's assignment:
     - The hub must refuse each hello of such a node as one of an unknown node. The refusal holds
       while the central inventory does not know the node.
     - The hub must register the node by the rules above once the central inventory knows it
       again.
     - The hub must keep these nodes in memory only. After a restart of the hub, such a node
       registers anew.
     - The hub must not close the link of a node whose hello names no assignment. The hub reads no
       assignment for that node.
7. **Streams.**
   - An edge node must offer its change stream over the hub link to every hub it links to.
   - An edge node must offer its trap stream only to the hub it follows (clause 12).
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
     the node must keep every entry above the position the PHP hub stored (clause 13). Only the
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
   - The pending ADR that lets the current sensor value travel over the hub link will supersede
     clauses 4, 5, and 7 of DAT-metrics-stay-local-sensor-excepted. A change stream entry may carry
     the current sensor value only once the maintainer has accepted that ADR.
8. **Configuration.**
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
9. **Calls.**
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
10. **Health.**
    - Each side must send a ping after 15 seconds without a frame, and end the link after 45
      seconds without one.
    - The node must report its version, the fill of its buffers, and the state of its metric stores
      when the hub asks.
11. **Shape.**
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
12. **Shadow operation and the followed hub.**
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
13. **The PHP-hub adapter and the acceptance.**
    - `imedge-adapter-php-hub` must not split.
    - Moving its translation into a shared crate is not a split in the sense of this clause. The
      ADR on the names of the PHP hub decides that move (the maintainer, 2026-11-30).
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
        (SEC-mtls-node-identity-roles §5, §6);
      - the position the PHP hub stored, as a floor of its retention, as for the followed hub
        (clause 7).
    - Once the operator has accepted the Rust hub, the edge node must leave out the PHP-hub adapter,
      its peer link, and the PHP hub's floor.

**Out of scope:**

- where the hub's MySQL adapter takes the translation of records into the PHP hub's tables from.
  The pending ADR on where the PHP hub's names may stand decides it, and how that adapter computes
  the PHP hub's checksums;
- the key of the credentials at rest on the hub, and how an edge node keeps credentials across a
  restart while its hub is unreachable;
- the channel of enrollment and the custody of the CA key;
- a relay between an edge node and its hub that forwards TCP without ending TLS;
- the local socket on an all-in-one host;
- deltas of an assignment in place of the whole one, which a later minor version may add.

## Latitude

- The values of the deadlines, the ping interval, the wait of a stream read, and the bound in
  entries of a stream answer, within the limits above. They need no ADR.
- The layout of the `.proto` files and the names of their messages. They need no ADR.
- The TCP port the hub listens on. It needs no ADR.

## Alternatives considered

- **Keep clause 6 as it was: a deleted node keeps its link and its last assignment.** The node
  goes on polling the targets and holding the credentials the operator removed it from. The
  maintainer ruled it out on 2026-12-07.
- **Send a deleted node an empty assignment and keep its link.** The node stops polling, but it
  stays linked as a node the central inventory does not know, and its change stream still flows
  into the hub. A node with no record has no place in the hub's stores.
- **Keep the dropped nodes durably, in the hub's state directory or the central database.** A
  dropped node would stay refused across a restart. The MySQL mode writes no table of its own into
  the PHP hub's schema, and a file of the hub would need its own lifecycle and a way to undo it.
  Kept in memory, a restart is the operator's way to admit the node again.
- **Refuse every node the central inventory does not know.** It would end the registration on the
  hello, which the PHP hub does and the mixed operation relies on.

- **Keep the PHP-hub protocol in step 2.** It keeps the netstring
  JSON-RPC, the hub's method names, the tables in every change stream entry, and the Redis-form
  positions. It keeps plain credentials on the wire and the relay problem of the backlog. The
  specification now rules it out.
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
  adapter needs today. No goal of step 2 asks for it. A relay that forwards TCP and keeps TLS end
  to end serves a segmented network without any of that.
- **Authorise at the last relay, with a list of peers.** The step 1 stopgap. Without relays the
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
  it, against ARC-roles-by-composition §5.
- **Split the PHP-hub adapter.** The split pays only where a Rust hub keeps the PHP mesh. Here it
  keeps none, so the whole adapter leaves an edge node with the PHP hub.

## Sources / Prior art

- The specification, [`SPECIFICATION.md`](../SPECIFICATION.md), *Strategy* and
  *Constraints*: step 2 and the protocol of the Rust hub.
- The PHP mesh protocol, `schema/php-hub/mesh-protocol.md`, and the PHP-hub adapter described in
  [`ARCHITECTURE.md`](../ARCHITECTURE.md).
- The backlog entries `forwarded-call-checked-against-the-relay.md`,
  `store-changes-by-the-own-hub.md`, `php-hub-cannot-ship-credentials-of-schema-15.md`, and
  `php-hub-listener-blocks-on-a-peer.md`.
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

## Consequences

- Positive:
  - The hub link names nothing of the PHP project, so the PHP-hub adapter leaves with the PHP hub.
  - G-9 and Q-4 hold on the wire: a credential travels sealed to one node, and a frame dump shows
    no secret.
  - Without relays, a call is authorised once at its origin on the hub. The backlog's relay
    problem and the list of peers of the store methods have no counterpart on the hub link.
  - The schema is a contract a test compares release by release, so hub and edge nodes update
    apart.
  - Q-6 holds by construction: a frame and the own queue stay within 64 MiB, and no message is
    passed on.
  - The hub's writer sets the pace of every stream, so 100 nodes cannot flood it.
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
    Rust hub, so the CA ticket comes before shadow operation with real edge nodes.
  - A segmented network that today reaches the hub through a PHP node needs a TCP relay or a
    firewall rule.
  - The 4-byte length prefix differs from the netstring of OPS-crates-chosen-per-port §8, which
    names the peer link of the PHP mesh.
- Negative / trade-offs of the amended clause 6:
  - A dropped node registers anew after a restart of the hub, since the hub keeps no durable
    record of the drop.
  - A node whose hello names no assignment stays linked after its record is deleted.
  - The link closes only once the hub reads the node's assignment: at the next change or
    periodic comparison, and not while the node has not acknowledged the assignment sent last.
- Follow-ups:
  - The architecture overview gains `imedge-link` and the two adapters.
  - The crates of this ADR join the choice of crates per port.
  - The ADR on where the PHP hub's names may stand, now that the hub link names none.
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
- An architecture test fails when `imedge-link` or either adapter depends on `imedge-wire` or on
  `imedge-adapter-php-hub`. It also fails when the source of one of them names any of these:
  - a table of the schema description;
  - a method only the PHP hub calls;
  - a routing message or a peer type of the PHP mesh;
  - a position in the form of a Redis stream ID.
- The dependency test of ARC-roles-by-composition fails when a composition crate wires the
  adapter of the other role.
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
