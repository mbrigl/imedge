# ARC-php-schema-in-shared-crate: The PHP hub's schema is translated in one shared crate, and its mesh stays in the edge's adapter

- **Status:** 🟢 accepted
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the crates `imedge-adapter-php-hub`, `imedge-php-schema`, and `imedge-adapter-php-mysql`, scenario destinations, inventory records in the domain and the state store, the peer link of an edge node in step 1, and the hub's local socket in MySQL mode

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
remote nodes run over that link too. Everything an edge node does only for the PHP hub stands in
one adapter, `imedge-adapter-php-hub`, so that the edge can drop it once its hub has switched.

The Rust hub of step 2 needs part of the same knowledge in MySQL mode:

- It reads and writes the tables and columns of the `inventory-feature` schema
  ([DAT-mysql-mode-ends-with-rest §3](DAT-mysql-mode-ends-with-rest.md)). Its MySQL adapter
  names them.
- It writes the change streams of its edge nodes as the PHP hub does (G-4). It needs the same
  translation, value conversions, and checksums as the edge.
- Its local socket serves Icinga Web 2. Icinga Web 2 shows a node's change stream through
  `node.getDbStream`, in the PHP hub's tables.

The hub must not depend on `imedge-adapter-php-hub`.
[ARC-roles-and-protocol-crates §5](ARC-roles-and-protocol-crates.md) forbids an
adapter to depend on another, and [API-hub-link-protocol §18](API-hub-link-protocol.md) forbids
the Rust hub to wire it. [ARC-roles-and-protocol-crates §10](ARC-roles-and-protocol-crates.md)
forbids a composition crate to depend on an adapter only the other role wires.

A composition crate may join two adapters. `crates/imedge-node/src/stream_view.rs` hands the
compat adapter a view of the change stream, built on the translation of `imedge-php-schema`. The
translation is data, `translation.toml`, and code in `lib.rs`, `rows.rs`, and `stored.rs` of that
crate. It performs no I/O.

The edge's PHP-hub adapter leaves an edge node once its hub has switched. The MySQL mode stays on
the hub until the Icinga Web 2 module uses REST. So the translation outlives the edge's adapter.

The default build of the hub must carry no code of the PHP schema
([DAT-mysql-mode-ends-with-rest §1](DAT-mysql-mode-ends-with-rest.md)). Code that rests on the
upstream schema names `inventory-feature` as its source, as
[`docs/CONVENTIONS.md`](../CONVENTIONS.md) says.

## Decision

We will translate inventory records into the PHP hub's schema in one shared crate, and keep the
PHP mesh in the edge's adapter.

1. **Records:** scenario destinations and the state store must work on inventory records of the
   domain. A record has a type, such as an interface or a sensor, a key, and fields, with names
   chosen for the domain. Change detection must work on the records.
2. **Translation:**
   - The crate `imedge-php-schema` must hold the translation as data.
   - It must map record type to table, field to column, and key to key properties.
   - It must hold the PHP hub's value conversions.
   - It must compute the PHP hub's checksums over the translated row.
   - It must translate a row of the PHP hub back into an inventory record.
   - It must perform no I/O, and must depend only on the domain crate and on crates without I/O.
   - It must hold no wire format, no SQL statement, and no method name of the PHP project.
   - No other crate may hold a translation of inventory records into the PHP hub's rows.
3. **Link:** `imedge-adapter-php-hub` must open and hold the peer link to the PHP hub.
   - It must hold the parts of the PHP nodes' wire format that only a peer link uses: the routing
     messages and the peer types.
   - It must hold the routing over that link, including the calls Icinga Web 2 forwards to remote
     nodes.
   - The netstring framing and the JSON-RPC forms must stay shared code. The compat RPC frames the
     local socket for Icinga Web 2 the same way.
4. **Trust:** `imedge-adapter-php-hub` must configure that link with the RSA CA of the PHP hub and
   the transition mode for PHP certificates.
   - It must build on the shared mTLS, identity, and role checks of `imedge-adapter-pki`.
   - `imedge-adapter-pki` must hold no PHP specifics.
5. **Calls:** `imedge-adapter-php-hub` must answer the hub's calls by translating them into the use
   cases of the application layer. This covers registration, setting credentials and targets, and
   reading the change stream with positions in the form of Redis stream IDs. It must grant its
   methods to the peer role itself.
6. **Boundary:**
   - A table or a column of the PHP hub's schema may stand only in `imedge-php-schema`,
     `imedge-adapter-php-hub`, and `imedge-adapter-php-mysql`.
   - A method only the PHP hub calls may stand only in `imedge-adapter-php-hub`.
   - A routing message or a peer type of the PHP mesh may stand only in `imedge-adapter-php-hub`.
   - The crate `imedge-contract-tests`, test data, and golden files may name each of these.
7. **The hub's MySQL adapter:**
   - The adapter `imedge-adapter-php-mysql` must implement the inventory repository and the
     configuration source on the `inventory-feature` schema.
   - It must take the translation of inventory records from `imedge-php-schema`.
   - It may write its own SQL against the tables of nodes, of the single instance lock, of
     targets, of credentials, and of tenants.
   - It must not depend on `imedge-wire`.
   - Only the composition crate of the hub may wire it, and only under the Cargo feature of the
     MySQL mode.
8. **Who uses the shared crate:**
   - Only `imedge-adapter-php-hub`, `imedge-adapter-php-mysql`, and the two composition crates may
     depend on `imedge-php-schema`.
   - `imedge-node` may depend on it only under its Cargo feature `php-hub`.
   - The composition crate of the hub may depend on it only under the Cargo feature of the MySQL
     mode.
   - A build of `imedge-hub` without that feature must hold neither `imedge-php-schema` nor
     `imedge-adapter-php-mysql`.
9. **The hub's local socket in MySQL mode:**
   - The hub's compat RPC may answer `node.getDbStream` with entries in the PHP hub's tables.
   - The composition crate of the hub must join the compat adapter and `imedge-php-schema` for it,
     as `imedge-node` does.
   - The hub's local socket must not answer a method only the PHP hub calls, such as
     `node.streamDbChanges`.

**Out of scope:**

- the compat RPC for Icinga Web 2 on an edge node's local socket. It keeps `getDbStream` with its
  Redis-form positions, through the view the edge's composition crate builds;
- whether the hub serves the local socket outside MySQL mode, which
  [API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md) decides;
- the tools for shadow operation and rollback, which do not run in a node;
- the hub link, which [API-hub-link-protocol](API-hub-link-protocol.md) decides.

## Latitude

None.

## Alternatives considered

- **Everything a node does for the PHP hub in one adapter, the translation included.**
  An earlier decision chose this for step 1: `imedge-adapter-php-hub` held the translation, and
  no other crate named a table or a column of the PHP hub's schema. The hub in MySQL mode
  needs the same translation and must not depend on the edge's adapter, so it did not stand.
  Narrowing only its boundary in a second ADR beside it would have left the translation in the
  edge's adapter.
- **Spread the PHP specifics over the domain, the scenarios, the state store, and the mesh and PKI
  adapters, as a straight port would.** That is the smallest translation from PHP. The switch of
  the hub would then have to unpick it from every layer.
- **Keep the PHP wire format and the PHP CA in the mesh and PKI adapters as switchable modes.** In
  step 1 the only peer is the PHP hub. Splitting its link over three crates would hide which part
  the switch of the hub drops.
- **Translate inside the compat RPC adapter.** That adapter stays for Icinga Web 2. Mixing in what
  serves only the PHP hub would hide the part the switch of the hub drops.
- **The hub's MySQL adapter keeps a translation of its own.** Each crate stays alone. Two
  translations of the same schema drift apart, and G-4 compares exactly what they write.
- **The hub's MySQL adapter depends on `imedge-adapter-php-hub`.** It reuses the edge's code as it
  stands. It breaks ARC-roles-and-protocol-crates §5 and API-hub-link-protocol §18, and
  brings the PHP mesh and its CA into the hub.
- **The translation moves into `imedge-wire`.** `imedge-wire` already holds shared PHP forms. Every
  edge build would carry the schema, a build without `php-hub` included. The compat adapter
  depends on `imedge-wire`, and the default hub would carry the schema against
  DAT-mysql-mode-ends-with-rest §1.
- **The translation moves into the domain or the application crate.** Both are free of the PHP
  hub's names, and the default hub would then carry them.
- **One adapter for both sides, the PHP-hub adapter grown to serve the hub's MySQL mode.** It
  breaks ARC-roles-and-protocol-crates §10: both composition crates would wire one adapter.
- **The hub's local socket answers `node.getDbStream` with entries in the words of the domain.** It
  needs no translation on the hub. Icinga Web 2 reads tables and checksums of the PHP hub, so its
  view of a node's change stream would break.
- **The hub's local socket answers `node.streamDbChanges` too.** It passes one more contract case.
  Only a PHP hub calls that method, and no PHP hub calls a Rust hub.

## Sources / Prior art

- The PHP hub's handling of a node connection and its ingest of `node.streamDbChanges`, in
  `inventory-feature` at the analysed commit of [`reference/README.md`](../reference/README.md),
  as `schema/php-hub/central-schema.md` describes it.
- [Target architecture, section 10](../reference/de/zielarchitektur.md).
- `crates/imedge-php-schema/src/`: the translation, its value conversions, and its checksums.
- `crates/imedge-node/src/stream_view.rs`: the composition crate joining two adapters.
- Alistair Cockburn, [Hexagonal architecture](https://alistair.cockburn.us/hexagonal-architecture/):
  an adapter per technology around ports, sharing no adapter.

## Consequences

- Positive:
  - One translation serves the edge in step 1, the hub in MySQL mode, the import, and shadow
    operation. A golden file proves it for all of them.
  - The edge keeps its rule: no crate of the edge but its adapter names the PHP mesh or the hub's
    calls.
  - A further technique such as gNMI writes the same records.
  - The default hub holds no code of the PHP schema.
  - The edge's adapter can leave an edge node while the hub keeps the translation.
- Negative / trade-offs:
  - One more translation layer, in a crate of its own. Golden comparisons with the PHP node pass
    through it.
  - Three crates may name the schema.
  - The edge's adapter is large, since it holds the whole link to the PHP hub.
  - The search of the architecture test finds tables only, not columns.
- Follow-ups:
  - The convention of commits of their own for PHP-hub work extends to all three crates.
  - Whether the move of the translation out of the edge's adapter counts as a split under
    API-hub-link-protocol §18.

## Enforcement

The architecture test in `crates/imedge-node/tests/architecture.rs` cites this ADR with
`Verifies:`:

- `no_crate_but_the_php_hub_adapter_names_the_php_hub` searches with an exempt list in two parts.
  The search for table names skips `imedge-php-schema`, `imedge-adapter-php-hub`,
  `imedge-adapter-php-mysql`, and `imedge-contract-tests`. The search for hub-only methods, routing
  messages, and peer types skips `imedge-adapter-php-hub` and `imedge-contract-tests` alone
  (clause 6). Its tests of the test are `a_php_hub_table_or_method_outside_the_adapter_is_found`,
  `a_php_hub_table_of_one_word_is_found_only_as_a_table`, and
  `a_php_hub_table_of_one_word_counts_in_a_rust_source_only_in_a_string`.
- `the_mysql_adapter_may_name_tables_and_no_call_of_the_php_mesh` asserts that a table name in
  `imedge-adapter-php-mysql` passes, and that a hub-only method or a peer type there fails.
- `the_php_schema_and_the_mysql_adapter_are_used_as_the_adr_says`, with its test of the test
  `a_use_of_the_schema_or_the_mysql_adapter_against_the_adr_is_found`, checks the dependency graph.
  It fails when a crate outside clause 8 depends on `imedge-php-schema`, or a composition crate
  depends on it other than optionally. It also fails when a crate but the hub's composition crate
  depends on `imedge-adapter-php-mysql`, or when that adapter depends on `imedge-wire`
  (clause 7).

Further tests cite this ADR with `Verifies:`:

- `crates/imedge-php-schema/tests/golden.rs` replays the golden scenario results through the
  translation. It compares them with the PHP node's stream entries in table, action, key,
  checksum, key properties, and value (clause 2). `crates/imedge-php-schema/src/` and its other
  tests, `producers.rs`, `rrd_files.rs`, and `schema.rs`, test the translation too.
- `crates/imedge-contract-tests/hub-rows.py` lets two hubs, a PHP hub and the Rust hub in MySQL
  mode, ingest the same change streams. The comparison of their rows finds no difference
  (clauses 2 and 7). `crates/imedge-adapter-php-mysql/tests/mysql.rs`,
  `crates/imedge-adapter-php-mysql/tests/streams.rs`, `crates/imedge-hub/tests/mysql.rs`, and
  `crates/imedge-hub/tests/mysql_streams.rs` test the MySQL adapter and its wiring (clause 7).
- `crates/imedge-contract-tests/rust-hub.py` runs the compatibility contract suite against the
  hub's local socket in MySQL mode. It runs the cases of `node.getDbStream`, and lists the cases
  of `node.streamDbChanges` as deviations, each with its reason in the architecture overview
  (clause 9). `crates/imedge-hub/tests/local_socket.rs` tests the same socket.
- The edge's PHP-hub adapter, its link, trust, and calls (clauses 3 to 5):
  `crates/imedge-adapter-php-hub/src/link.rs`, `crates/imedge-adapter-php-hub/src/stream.rs`,
  `crates/imedge-adapter-php-hub/src/targets.rs`, and the tests `links.rs`, `mesh.rs`, and
  `withheld.rs` under `crates/imedge-adapter-php-hub/tests/`; on the edge,
  `crates/imedge-node/src/peer_links.rs` and the tests `compat_over_links.rs`, `golden_stream.rs`,
  `peer_links.rs`, `php_hub_peer_link.rs`, `rrd_files.rs`, and `switched_rows.rs` under
  `crates/imedge-node/tests/`; and `crates/imedge-app/src/calls.rs`.

`scripts/check-build.sh` fails when `cargo tree` of `imedge-hub` without the MySQL feature lists
`imedge-php-schema` or `imedge-adapter-php-mysql` (clause 8).

**Not mechanically decidable:** the search matches table names only, not column names. Column names
such as `name` or `uuid` are common words, so the review judges where a column of the PHP hub's
schema stands.
