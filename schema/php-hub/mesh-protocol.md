# Wire protocol of the PHP nodes

How PHP nodes talk to each other over a peer link, and to Icinga Web 2 over their local socket,
described for a developer who does not read PHP. In step 1 of the migration a Rust edge node
speaks this protocol to the unchanged PHP hub
([API-mixed-operation-compatible](../../docs/adr/API-mixed-operation-compatible.md)). The framing
and the JSON-RPC forms hold on both the peer link and the local socket and are shared code of the
node (`crates/imedge-wire`); the routing messages and the peer types hold only on a peer link and
belong to the PHP-hub adapter
([ARC-php-hub-rows-in-adapter §3](../../docs/adr/ARC-php-hub-rows-in-adapter.md)).

Analysed commits:

- node 65f829b619116f7222462ac087e53e822fb4b3f8
- inventory-feature 5701d2b0bad4f84d69fb29b79f0ce3b7b4bc09c5
- snmp-feature e2647753a87211ed5b7c6851955d05b6f69ea66b

The commits are those of [`docs/reference/README.md`](../../docs/reference/README.md). The
libraries the node pulls in for the framing, the JSON-RPC messages, the routes, and the change
stream were read at the versions its lock file names. This file restates the protocol in its own
words and structure; it copies no file of the PHP repositories. The messages of a recorded peer
link are in
`crates/imedge-contract-tests/cases/peer-link.json`.

LICENSE-PENDING(im-edge/node@65f829b): interface — the netstring framing, the JSON-RPC messages,
the connection set-up, the routing messages, the peer types, and the change stream answer

LICENSE-PENDING(im-edge/inventory-feature@5701d2b): interface — the hub's calls to a node over a
peer link, their order and timing

LICENSE-PENDING(im-edge/snmp-feature@e264775): interface — the forms of the credentials and
targets the hub sends

## Framing

A connection carries a stream of frames in both directions. A frame is a netstring:

- the length of the payload in bytes, as decimal ASCII digits;
- a colon;
- the payload, one JSON-RPC message encoded as JSON in UTF-8;
- a comma.

`{"a":1}` travels as `7:{"a":1},`. A receiver reads frames back to back and acts on each one when
its comma has arrived; one read may hold several frames, or part of one.

The PHP reader looks for the colon within the first ten bytes of a frame. A length of more than
nine digits, a length that is not all digits, or a payload not followed by a comma ends the
connection. A payload that is no JSON or no valid message is logged and skipped; the third such
payload on a connection ends it.

## JSON-RPC messages

Every payload is a JSON object with the member `"jsonrpc": "2.0"`. Three kinds of message exist:

- **Request** — `method` (a string), `params`, and an `id`. It expects a response with the same
  id.
- **Notification** — `method` and `params`, and no `id` or a null one. It expects no response.
  The local socket sends log lines as notifications.
- **Response** — the `id` of the request it answers and either `result`, which may be null, or
  `error`, an object with an integer `code`, a string `message`, and optional `data`.

Rules of the forms:

- `params` is an object of named parameters, an array of positional ones, or null. A PHP node
  always writes `params`, null where a call has none.
- An `id` is a string, a number, or a boolean. A PHP node picks a random integer between 1 and
  10⁹ that none of its pending requests on that connection uses. Responses may come in any order;
  the id pairs them.
- A PHP node gives up on a request after 300 seconds without a response.
- Members beyond those of JSON-RPC are the message's extra properties. A PHP node keeps them and
  refuses a message whose extra properties use a name of JSON-RPC (`jsonrpc`, `method`, `id`,
  `params`, `result`, `code`, `error`).
- The order of members carries no meaning.

Error codes the PHP nodes send:

| Code | Meaning |
| --- | --- |
| -32700 | The payload is no JSON. |
| -32600 | The JSON is no valid message. |
| -32601 | No such method: the message is the method name after a fixed text. |
| 32602 | Invalid parameters. The PHP nodes send it without the minus sign that JSON-RPC defines. |
| 32603 | The method failed; the message is the exception's text with its PHP source file and line. The PHP nodes send it without the minus sign. |
| -32004 | No such target, see below. |

### The target of a message

The extra property `target`, a node UUID, names the node a request or a notification is meant
for. A node whose own UUID it is, or a message without it, handles the call itself. Any other node
passes the message on unchanged, id included, over the connection to the target, directly or along
a route, and relays the response back. With no connection to the target it answers the error
-32004, whose message starts with `I am not <target>` and lists its connections. A notification
for an unreachable target is dropped.

Icinga Web 2 uses `target` on the local socket to reach remote nodes, so the property belongs to
the shared forms; the routing it triggers over a peer link belongs to the PHP-hub adapter.

A Rust node ends a page of `snmp.walk` before the binding that would take the JSON of its answer
past 16 MiB, with one binding at least, as it ends an answer of the change stream, so that the
answer fits a Rust node's frame bound of 64 MiB where it crosses a peer link. Such a page holds
fewer bindings than its `limit`, and the client asks for the next page with `nextOid` set to the
last OID of the page, as after a full page. It ends an answer of `snmp.getDiscoveryJobResults`
the same way, before the candidate, by address, that would pass 16 MiB. That method has no
continuation, so the client of such a job gets its first candidates, and the node logs once per job
that the answer was cut. An answer of `snmp.streamDiscoveryJobResults` stays under the bound, since
the stream of a job keeps its last 1,000 candidates, as the PHP node's does. An answer of
`snmp.scenario` alone has no bound in bytes: a table scenario walks each of its columns up to
10,000 rows, so such an answer may pass 64 MiB and end the link it would cross.

## Connection set-up

A peer link is a TCP connection with TLS on top, to a listener address the operator chooses, such
as port 5661 in the PHP node's examples.
The edge node connects to the hub's listener. The hub keeps no connection of its own to an edge
node.

1. **Certificates.** Every node holds a key and a certificate whose common name is its UUID. The
   hub holds the CA: it signs the certificate signing request of each node, and each node trusts
   the CA's certificate. A node creates its key with a self-signed certificate the first time it
   listens or connects.
2. **TLS.** Both sides present their certificate and check the other's chain against the CAs
   they trust. Neither checks the host name. A listener whose own certificate is still self-signed
   checks no peer, and then cannot read the peer's name, so such a link fails.
3. **Identity.** Each side takes the common name of the other's first certificate as the other's
   node UUID.
4. **Routing messages.** Each side then sends `node.getDirectlyConnectedNodes` to the other, see
   below, and records the other as a directly connected peer. The hub's listener runs the TLS
   handshake and waits for this answer in the path that accepts connections, without a timeout,
   before it accepts the next connection. So:
   - a peer that stalls its handshake or never answers blocks the listener without ending it;
   - a peer that closes the link before it answers ends the hub's listener: the hub accepts no
     connection on it until it listens again.
5. **Calls.** The features of each side learn of the new peer. On the hub, the inventory feature
   starts its calls, see *The hub's calls to a node*.

### Certificates and TLS parameters

What a PHP hub of the analysed commits issues and negotiates, as a Rust node with rustls on
`ring` met it in the Dev Container (OpenSSL 3.5 under PHP):

- **The CA certificate**, made on the hub's first `ca.getCaCertificate` or `ca.sign`: an RSA key
  of 4096 bits, signed with SHA-256 and PKCS#1 v1.5, the subject `CN=IMEdge CA`, valid for
  15 years. Its extensions are basic constraints (critical, a CA), a subject key identifier, and
  key usage (critical, certificate and CRL signing).
- **A node certificate**, from `ca.sign` of a certificate signing request: signed like the CA
  certificate and valid for three months. It takes the subject and the public key of the request
  and replaces every extension the request asks for with its own:
  - basic constraints (critical, no CA);
  - key usage (critical, digital signature and key encipherment);
  - extended key usage for both server and client authentication;
  - subject and authority key identifiers;
  - a subject alternative name that is a DNS name: the common name of the request, the node's
    UUID.

  The CA signs a request of an ECDSA P-256 key as well as one of RSA; a URI the request names as
  a subject alternative name does not reach the certificate.
- **A PHP node's own key** is RSA of 2048 bits; its request is signed with SHA-512.
- **TLS**: the hub's listener negotiates TLS 1.3 with `TLS_AES_256_GCM_SHA384` and the group
  X25519, signs with `rsa_pss_rsae_sha256`, sends its certificate with the CA certificate behind
  it, and requires a client certificate. No SHA-1 signature and no key under 2048 bits takes part.
  The listener's TLS context sets TLS 1.2 as its lowest version, and it takes TLS 1.2 with
  `ECDHE-RSA-AES128-GCM-SHA256` when the client offers no more; a hub built on an OpenSSL older
  than 1.1.1, such as that of RHEL 7, knows TLS 1.2 alone. The Rust node offers TLS 1.3 first and
  TLS 1.2 with the safe cipher suites of rustls.

A client that checks the hub's name can check the hub's UUID as a DNS name.

When the link closes, each side drops the peer and its routes. A node keeps trying to reconnect a
persisted connection.

## Routing messages

- **`node.getDirectlyConnectedNodes`**, no parameters. The result is an object keyed by node UUID.
  Each value holds `state`, always `connected`, `peerIdentifier`, the UUID again, and
  `peerAddress`: the UUID once more for a node over a peer link, or `process:///<pid>` for a
  worker process of the node. A node with no connection answers an empty array. The receiver
  learns a route to each listed node but itself, one hop away through the peer that answered.
  The Rust node also learns none to its own hubs or a node it links to itself: calls for one of
  them wait for the direct link.
  `node.getConnections`, which Icinga Web 2 calls, answers in the same form.
- **`node.getActiveRoutes`**, no parameters. The result lists routes with `target`, `via`, and
  `distance`. The PHP nodes of the analysed commits offer it but call it nowhere: the PHP node's
  only mention is a commented-out call in `src/Rpc/RpcConnections.php`, and the Icinga Web 2
  module never calls it. The Rust node does not serve it, by the maintainer's decision of
  2026-11-29, since no caller needs it: it leaves it out of `node.getAvailableMethods` and answers
  it -32601 as a method it does not have. Only the contract harness asks it, of the PHP hub.

The PHP node declares a limit of 30 hops for a route but enforces none, and the messages carry no
hop count. The Rust node passes a request on under an id of its own on the next link, so an id
does not identify a request from node to node. The Rust node bounds what circles by content: the
method, `params`, and extra properties, `target` among them, whatever the id and the link.

- A request of which 8 passages through the node wait for their response already is answered
  -32004, `I am not <target>, and the same request already passes through me 8 times, …`. A
  request that circles adds a passage per lap, so the loop ends after a few laps. The passages of
  the node's own hubs count apart from those of other peers.
- A notification of the same content as one it passed on within 2 seconds is dropped.

Nothing on the wire changes.

## Peer types

A PHP node classes the other side of a link:

- **CONTROL** — an incoming link, whoever connected to the listener;
- **PEER** — an outgoing link whose certificate chains to a trusted CA;
- **ANONYMOUS** — any other link.

The PHP nodes of the analysed commits compute the type but do not use it. A feature that a link
finds already loaded is told of the link as `ANONYMOUS`; a feature loaded after the link is up is
told of it as `CONTROL`. No feature acts on the type, and every link offers the same methods: the
node's own and those of every loaded feature. No call on the wire depends on the type. The roles
of the Rust node
([SEC-mtls-node-identity-roles](../../docs/adr/SEC-mtls-node-identity-roles.md)) decide what it
grants instead.

## The hub's calls to a node

Once a link is up, the hub's inventory feature calls the node in this order:

1. `node.getName`, no parameters. The result is the node's name. A name that contains `/` is taken
   for a sub-process, and the hub calls nothing more. A failed call ends the calls too.
2. `node.getAvailableMethods`, no parameters. The result is an object keyed by method name; the
   hub reads only the names. It then registers the node in its table `datanode` by UUID and name,
   unless the UUID is there already. Two nodes of one name cannot both register.
3. `snmp.setCredentials`, if the node offers it, with the named parameter `credentials`: an array
   of the rows of `snmp_credential` that a target or a discovery candidate of the node uses. A row
   holds its columns in plain text, a null column left out: `credential_uuid`, `credential_name`,
   `snmp_version` (`1`, `2c`, or `3`), `security_name` (the community for v1 and v2c), and
   `security_level`, and for SNMPv3 `auth_protocol`, `auth_key`, `priv_protocol`, and `priv_key`.
   The node answers `true`. The PHP node fails the call with the error code 32603 when it holds
   a target of an SNMPv3 row whose pass phrase has fewer than 8 characters; holding no target of
   it, it takes the row and fails step 4 instead. It takes an empty SNMPv3 user and one longer
   than 32 octets.
4. `snmp.setKnownTargets`, right after, with the named parameter `targets`: an object keyed by
   target UUID, the targets of the node whose lifecycle enables monitoring or discovery, ordered by
   address. Each value holds `identifier` (the UUID), `address` (`<ip>:<port>`),
   `credentialUuid`, `state` (`pending`, `reachable`, or `failing`, `pending` where the hub holds
   no health), and `capabilities`, an empty array. The node answers `true`.
5. `node.streamDbChanges`, if the node offers it, one second after the start, with one positional
   parameter: the position after which the node returns entries. The hub starts from the last
   entry it holds of the node in its own Redis, or `0-0`. While the answer holds entries the hub
   calls again at once from the last position; after a null answer or an error it waits 2 seconds.
   It stops when the link closes.

A failure of step 3 skips step 4. A failure of step 3 or 4 is logged and the calls go on with
step 5. The schema description says
what the hub does with the entries
([`central-schema.md`](central-schema.md#change-stream-entries)).

## The change stream answer

`node.streamDbChanges` answers null when no entry follows the position. A PHP node whose Redis is
not up yet answers an empty array instead; the hub then reads its first member, finds none, and
calls again at once, in a tight loop until the node answers otherwise. A Rust node must answer null,
never an empty array, when it has nothing to return. Otherwise the answer is an array of two
members:

- the stream name, `db-stream-<node UUID>`;
- an array of entries in stream order, at most 10,000. Each entry is an array of its position and
  its fields.

A Rust node also ends an answer before the entry that would take its JSON past 16 MiB, with one
entry at least, so that it fits a Rust node's frame bound of 64 MiB; the hub reads on from the last
position it holds, as it does after 10,000 entries. A PHP node caps an answer by its entries alone.

A position has the form of a Redis stream ID, `<milliseconds>-<sequence>`. The fields are a flat
array of names and values, all strings, in this order:

- `action`: `create`, `update`, or `delete`;
- `table`, `key`, and `keyProperties`, the last a JSON array encoded as a string;
- on `create` and `update` only: `checksum` and `value`, the latter a JSON object encoded as a
  string.

What each field means is in
[`central-schema.md`](central-schema.md#change-stream-entries).
