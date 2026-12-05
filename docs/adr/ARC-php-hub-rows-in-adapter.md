# ARC-php-hub-rows-in-adapter: Everything a node does for the PHP hub sits in one adapter

- **Status:** ⚪ superseded by [ARC-php-schema-in-shared-crate](ARC-php-schema-in-shared-crate.md)
- **Date:** 2026-11-21
- **Deciders:** Project maintainer
- **Applies to:** the crate `crates/imedge-adapter-php-hub/`, scenario destinations, inventory records in the domain and the state store, and the peer link of an edge node in step 1

## Context

In step 1 a Rust edge node talks to the unchanged PHP hub
([API-mixed-operation-compatible](API-mixed-operation-compatible.md)). The hub expects the node
to do a number of things:

- speak its wire format: netstring framing, JSON-RPC forms, routing messages, and peer types;
- trust its RSA CA and accept PHP certificates in a transition mode
  ([SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md));
- answer its calls: `node.getName`, `node.getAvailableMethods`, `snmp.setCredentials`, and
  `snmp.setKnownTargets` with credentials in plain text, under the peer role;
- serve `node.streamDbChanges` with positions in the form of Redis stream IDs. The hub writes each
  entry into its MySQL database without translating it, so every entry names a table, a key,
  column values, and a checksum.

In step 1 an edge node's only peer link is the one to the hub. Calls that Icinga Web 2 forwards to
remote nodes run over that link too.

In step 2 the Rust hub serves Rust nodes only and may replace all of this. In MySQL mode it writes
the same tables for Icinga Web 2
([DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md)); in SQLite mode it keeps
its own schema ([DAT-central-store-own-schema](DAT-central-store-own-schema.md)).

On 2026-11-21 the maintainer asked that the node not know the MySQL structure, and that every part
specific to the PHP hub sit in one adapter of the node. Step 2 can then replace that adapter and
leave the rest of the node as it is.

## Decision

We will put everything a node implements only for the PHP hub into the adapter
`imedge-adapter-php-hub`. The domain, the application layer, the collectors, the state store, the
metric store, and the compat RPC stay free of it.

1. **Records:** scenario destinations and the state store work on inventory records of the domain.
   A record has a type, such as an interface or a sensor, a key, and fields, with names chosen for
   the domain. Change detection works on the records.
2. **Translation:** the adapter holds the translation as data. It maps record type to table, field
   to column, and key to key properties, and it computes the PHP hub's checksums over the translated
   row.
3. **Link:** the adapter opens and holds the peer link to the PHP hub. It holds the parts of the
   PHP nodes' wire format that only a peer link uses, the routing messages and the peer types, and
   the routing over that link, including the calls Icinga Web 2 forwards to remote nodes. The
   netstring framing and the JSON-RPC forms are shared code, because the compat RPC frames the local
   socket for Icinga Web 2 the same way.
4. **Trust:** the adapter configures that link with the RSA CA of the PHP hub and the transition
   mode for PHP certificates. It builds on the shared mTLS, identity, and role checks of
   `imedge-adapter-pki`, which hold no PHP specifics.
5. **Calls:** the adapter answers the hub's calls by translating them into the use cases of the
   application layer. This covers registration, setting credentials and targets, and reading the
   change stream with positions in the form of Redis stream IDs. It grants its methods to the peer
   role itself.
6. **Boundary:** no crate other than the adapter names a table or a column of the PHP hub's schema,
   a method only the hub calls, or a routing message or peer type of the PHP mesh. Test data and
   golden files are exempt.

**Out of scope:**

- the compat RPC for Icinga Web 2 on the local socket. It serves Icinga Web 2 permanently and keeps
  `getDbStream` with its Redis-form positions; the adapter may share that code.
- the tools for shadow operation and rollback, which do not run in the node;
- the protocol between the Rust hub and Rust nodes in step 2.

## Latitude

None.

## Alternatives considered

- **Spread the PHP specifics over the domain, the scenarios, the state store, and the mesh and PKI
  adapters, as a straight port would.** That is the smallest translation from PHP. Step 2 would
  then have to unpick it from every layer.
- **The hub translates.** That is the clean end state, but it cannot happen in step 1, where the
  hub is the unchanged PHP hub.
- **Keep the PHP wire format and the PHP CA in the mesh and PKI adapters as switchable modes.** In
  step 1 the only peer is the PHP hub. Splitting its link over three crates would hide which part
  step 2 replaces.
- **Translate inside the compat RPC adapter.** That adapter stays for Icinga Web 2. Mixing in what
  serves only the PHP hub would hide the part step 2 drops.

## Sources / Prior art

- The PHP hub's handling of a node connection and its ingest of `node.streamDbChanges`
  (inventory-feature at the analysed commit of [`reference/README.md`](../reference/README.md)).
- [Target architecture, section 10](../reference/de/zielarchitektur.md).

## Consequences

- Positive:
  - The node apart from the adapter carries no MySQL names, no PHP mesh routing, and no PHP CA.
  - A further technique such as gNMI writes the same records.
  - Step 2 replaces one crate with an adapter for the Rust hub.
- Negative / trade-offs:
  - One more translation layer.
  - Golden comparisons with the PHP node pass through the adapter.
  - The adapter is large, since it holds the whole link to the hub.
- Follow-ups:
  - The protocol ticket puts the PHP mesh's routing messages and peer types into the adapter, and
    the netstring and JSON-RPC framing into shared code.
  - The mesh and PKI ticket builds the link to the hub in the adapter, on shared mTLS building
    blocks.
  - The scenario ticket defines the record types and the translation data.
  - The state store and stream, node methods, and discovery tickets put their hub methods into the
    adapter.

## Enforcement

- A test in `imedge-adapter-php-hub` replays the golden scenario results through the translation.
  It compares them with the PHP node's stream entries in table, action, key, checksum, key
  properties, and value.
- A check searches every crate except the adapter, test data excluded, and fails on a hit. It looks
  for:
  - the table names of the schema description;
  - the names of the methods only the hub calls;
  - the routing messages and peer types of the PHP mesh, once the protocol ticket names them.
- Both cite this ADR with a `Verifies:` marker.
