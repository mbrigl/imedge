# ARC-php-schema-in-shared-crate: The PHP hub's schema is translated in one shared crate, and its mesh stays in the edge's adapter

- **Status:** 🟡 proposed
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the crates `imedge-adapter-php-hub`, `imedge-php-schema`, and `imedge-adapter-php-mysql`, scenario destinations, inventory records in the domain and the state store, the peer link of an edge node in step 1, and the hub's local socket in MySQL mode
- **Supersedes:** [ARC-php-hub-rows-in-adapter](ARC-php-hub-rows-in-adapter.md)

## Context

[ARC-php-hub-rows-in-adapter](ARC-php-hub-rows-in-adapter.md) puts everything an edge node does
only for the PHP hub into `imedge-adapter-php-hub`. Its clause 6 lets no other crate name a table
or a column of the PHP hub's schema, a method only the hub calls, or a routing message or a peer
type of the PHP mesh. Its clause 2 puts the translation of inventory records into the PHP hub's
rows into that adapter. The architecture test `no_crate_but_the_php_hub_adapter_names_the_php_hub`
in `crates/imedge-node/tests/architecture.rs` enforces clause 6 for tables, methods, routing
messages, and peer types. It does not find columns.

Step 2 breaks that boundary in three places:

- In MySQL mode the hub reads and writes the tables and columns of the `inventory-feature` schema
  ([DAT-hub-optionally-on-php-mysql §3](DAT-hub-optionally-on-php-mysql.md)). Its MySQL adapter
  must name them.
- In MySQL mode the hub writes the change streams of its edge nodes as the PHP hub does (G-4). It
  needs the same translation, value conversions, and checksums that the edge's adapter holds.
- In MySQL mode the hub's local socket serves Icinga Web 2. Icinga Web 2 shows a node's change
  stream through `node.getDbStream`, in the PHP hub's tables
  (`docs/plan/hub/19-icinga-web-2-through-the-hub.md`).

The hub must not depend on `imedge-adapter-php-hub`.
[ARC-hexagonal-ports-adapters §6](ARC-hexagonal-ports-adapters.md) forbids an adapter to depend on
another, and [API-hub-node-protocol §13](API-hub-node-protocol.md) forbids the Rust hub to wire
it. [ARC-roles-by-composition §5](ARC-roles-by-composition.md) forbids a composition crate to
depend on an adapter only the other role wires. API-hub-node-protocol leaves the source of the
hub's translation to this decision.

The edge already joins its adapters in the composition crate.
`crates/imedge-node/src/stream_view.rs` hands the compat adapter a view of the change stream. The
view is built on the `Translation` of the PHP-hub adapter. The translation is data,
`translation.toml`, and code in `lib.rs` and `rows.rs` of the adapter. It performs no I/O.

The edge's PHP-hub adapter leaves an edge node once its hub has switched. The MySQL mode stays on
the hub until the Icinga Web 2 module uses REST. So the translation outlives the edge's adapter.

The default build of the hub must carry no code of the PHP schema
([DAT-hub-optionally-on-php-mysql §1](DAT-hub-optionally-on-php-mysql.md)). Code that rests on the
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
- the hub link, which [API-hub-node-protocol](API-hub-node-protocol.md) decides.

## Latitude

None.

## Alternatives considered

- **Narrow clause 6 of ARC-php-hub-rows-in-adapter in a second ADR, and leave the rest.** An
  accepted ADR changes only by supersession. A second ADR beside it would leave clause 2 in force,
  which puts the translation in the edge's adapter, and the hub could not use it.
- **The hub's MySQL adapter keeps a translation of its own.** Each crate stays alone. Two
  translations of the same schema drift apart, and G-4 compares exactly what they write.
- **The hub's MySQL adapter depends on `imedge-adapter-php-hub`.** It reuses the translation as it
  stands. It breaks ARC-hexagonal-ports-adapters §6 and API-hub-node-protocol §13, and brings the
  PHP mesh and its CA into the hub.
- **The translation moves into `imedge-wire`.** `imedge-wire` already holds shared PHP forms. Every
  edge build would carry the schema, a build without `php-hub` included. The compat adapter
  depends on `imedge-wire`, and the default hub would carry the schema against
  DAT-hub-optionally-on-php-mysql §1.
- **The translation moves into the domain or the application crate.** Both are free of the PHP
  hub's names today, and the default hub would then carry them.
- **One adapter for both sides, the PHP-hub adapter grown to serve the hub's MySQL mode.** It
  breaks ARC-roles-by-composition §5: both composition crates would wire one adapter.
- **The hub's local socket answers `node.getDbStream` with entries in the words of the domain.** It
  needs no translation on the hub. Icinga Web 2 reads tables and checksums of the PHP hub, so its
  view of a node's change stream would break.
- **The hub's local socket answers `node.streamDbChanges` too.** It passes one more contract case.
  Only a PHP hub calls that method, and no PHP hub calls a Rust hub.

## Sources / Prior art

- [ARC-php-hub-rows-in-adapter](ARC-php-hub-rows-in-adapter.md) and its enforcement in
  `crates/imedge-node/tests/architecture.rs`.
- `crates/imedge-adapter-php-hub/src/lib.rs`, `rows.rs`, and `translation.toml`: the translation
  this ADR moves.
- `crates/imedge-node/src/stream_view.rs`: the composition crate joining two adapters.
- The hub plan, `docs/plan/hub/spec.md`, *ADR impact* decision 5, and its tickets 16 to 20.
- `inventory-feature` at the analysed commit of [`reference/README.md`](../reference/README.md),
  as `schema/php-hub/central-schema.md` describes it.
- Alistair Cockburn, [Hexagonal architecture](https://alistair.cockburn.us/hexagonal-architecture/):
  an adapter per technology around ports, sharing no adapter.

## Consequences

- Positive:
  - One translation serves the edge in step 1, the hub in MySQL mode, the import, and shadow
    operation. A golden file proves it for all of them.
  - The edge keeps its rule: no crate of the edge but its adapter names the PHP mesh or the hub's
    calls.
  - The default hub holds no code of the PHP schema.
  - The edge's adapter can leave an edge node while the hub keeps the translation.
- Negative / trade-offs:
  - One more crate, and a move of the translation and its tests out of the edge's adapter.
  - Three crates may name the schema, where one did.
  - The search of the architecture test still finds tables only, not columns.
  - Every citation of ARC-php-hub-rows-in-adapter moves to this ADR when it is accepted.
- Follow-ups:
  - The convention of commits of their own for PHP-hub work, which names only the edge's adapter,
    extends to the two new crates.
  - Whether moving the translation counts as a split under API-hub-node-protocol §13.

## Enforcement

The architecture test in `crates/imedge-node/tests/architecture.rs` cites this ADR with
`Verifies:`, and changes as follows:

- The exempt list splits in two. The search for table names skips `imedge-php-schema`,
  `imedge-adapter-php-hub`, `imedge-adapter-php-mysql`, and `imedge-contract-tests`. The search for
  hub-only methods, routing messages, and peer types skips `imedge-adapter-php-hub` and
  `imedge-contract-tests` alone (clause 6).
- A test of the test asserts that a table name in `imedge-adapter-php-mysql` passes, and that a
  hub-only method or a peer type there fails.
- A check of the dependency graph fails when a crate outside clause 8 depends on
  `imedge-php-schema`. It also fails when a composition crate depends on it other than optionally.
- The same check fails when a crate but the hub's composition crate depends on
  `imedge-adapter-php-mysql`, or when that adapter depends on `imedge-wire` (clause 7).

Further tests cite this ADR with `Verifies:`:

- A test in `imedge-php-schema` replays the golden scenario results through the translation. It
  compares them with the PHP node's stream entries in table, action, key, checksum, key
  properties, and value (clause 2).
- Two hubs, a PHP hub and the Rust hub in MySQL mode, ingest the same change streams. The
  comparison of their rows finds no difference (clauses 2 and 7).
- The compatibility contract suite against the hub's local socket in MySQL mode passes
  `node.getDbStream`. It lists `node.streamDbChanges` as a deviation, with this ADR as its reason
  (clause 9).

`scripts/check-build.sh` fails when `cargo tree` of `imedge-hub` without the MySQL feature lists
`imedge-php-schema` or `imedge-adapter-php-mysql` (clause 8).

**Not mechanically decidable:** the search matches table names only, not column names. Column names
such as `name` or `uuid` are common words, so the review judges where a column of the PHP hub's
schema stands.
