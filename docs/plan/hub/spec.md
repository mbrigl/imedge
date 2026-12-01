# Spec: The Rust hub (step 2 of the migration)

## Problem

Operators who switched their edge nodes to Rust still run the PHP hub: a PHP node with the
inventory and metrics features, its Redis instances, and its central MySQL or MariaDB database.
The PHP hub holds the database credentials and ships SNMP credentials over peer links as plain
JSON. Every holder of a certificate of its RSA CA is a peer, and no certificate carries a node
UUID or a role. Its check for a second instance on the same database always answers "no". Its
listener stalls behind one slow peer. At the analysed commits it cannot ship a credential of a
database at schema version 15.

An installation without Icinga Web 2 still runs a database server that serves no client but the
hub. Integrators who want inventory and measurements in Grafana or in scripts have only the Icinga
Web 2 module, its SQL, and the PHP JSON-RPC methods. SNMP traps of monitored devices reach no part
of IMEdge.

## Solution

The operator installs the program `imedge-hub` beside the Rust edge nodes. By default the hub
stands apart from Icinga Web 2:

- it keeps the central inventory, targets, credentials, and tenants in an embedded SQLite
  database of its own, credentials encrypted, with a backup command that copies it while the hub
  runs;
- each Rust edge node links to it over the hub link, a versioned protocol of its own: the hub
  registers the node, follows its change stream and its trap stream, hands it exactly the targets
  and credentials of its assignment and tenant, each secret sealed to that node, and calls the
  operations of its management port;
- integrators and scripts read and write over a versioned REST interface with a token per tenant,
  built as generic resources plus a few special operations; that interface covers every read and
  write of today's Icinga Web 2 module;
- the hub stores the performance data of Icinga 2 in RRD files of its own, and optionally exports
  measurements to ClickHouse;
- edge nodes receive SNMP traps and informs, and the hub forwards each trap to the Icinga API;
- the hub's CA issues node certificates with UUID and roles on ECDSA, and a new node enrolls with
  a one-time token.

For an installation with today's Icinga Web 2, a build of the hub with the MySQL mode compiled in
runs on the PHP hub's MySQL or MariaDB database with the schema unchanged. Icinga Web 2 keeps
reading and writing that database and reaches the edge nodes through the hub's local socket. A hub
in MySQL mode serves no REST interface, by the maintainer's decision of 2026-12-01; Grafana and
scripts there keep the module's own endpoints. The same build imports a PHP hub's database into the
SQLite database once.

The operator runs the Rust hub beside the PHP hub in shadow operation, reads a comparison of the
two, and then switches the hub in one maintenance window, with a rollback until the hub is
accepted.

By the maintainer's decision of 2026-11-30, the tickets are built while step 1 rolls out. Only the
switch of the hub waits until every edge node runs Rust; that is an operational precondition of
the switch, not a ticket.

## Existing behaviour

The PHP hub is the behaviour to keep where the hub takes over its data, at the commits of the
reference. What pins it today:

- The schema description pins how the PHP hub writes change stream entries: value conversions,
  a create of an existing row skipped, updates and deletes by key properties, and a node's stream
  stopped on an entry it cannot write. The comparison of the rows the PHP hub writes for a Rust and
  a PHP edge node, and the golden change stream entries, pin what reaches the hub.
- The protocol description pins the PHP hub's calls to a node: registration by UUID and name, the
  shipping of credentials and targets, and the polling of the change stream. The contract fixture
  of a PHP hub and a PHP edge node with MariaDB recorded them. The hub link replaces these calls;
  they stay what the edge node serves the PHP hub until the hub switches.
- The compatibility contract suite pins the local socket for Icinga Web 2 (Q-5). It runs against a
  node's socket. The hub's local socket in MySQL mode passes it, except for the deviations its
  ticket lists.
- Nothing pins the PHP hub's ingest against a second implementation. The ingest ticket of the
  MySQL mode writes the comparison of the rows two hubs write from the same change streams (G-4).
- Nothing automated pins what Icinga Web 2 reads and writes. The Icinga Web 2 stand-up of the
  benchmark serves manual checks. The first REST ticket maps the module at the analysed commit in
  a coverage table, one row per table of the central schema, and the MySQL-mode tickets drive the
  module over HTTP.
- Nothing describes or pins how the metrics feature stores Icinga performance data. The Icinga
  ingest ticket records that behaviour first, against the PHP metrics feature.

What changes on the edge's side:

- The edge's program loses the roles hub and all-in-one. It refuses a configuration of either
  role, and its migration of a PHP node refuses a PHP node with the duties of a hub, naming
  `imedge-hub`. The import tests of the edge pin the migration today; the tests that expect the
  role all-in-one change with a stated reason.
- The edge node gains the hub link beside its peer link to the PHP hub. The peer link, the PHP-hub
  adapter, and the transition mode stay as step 1 left them until the operator accepts the Rust
  hub (API-hub-node-protocol §13).

What must stay: the Rust edge node of step 1 with its PHP-hub adapter, which serves the PHP hub
until the hub switches; the local socket and its contract; the `inventory-feature` schema in MySQL
mode; the RRD files of the hub.

How data gets across:

- MySQL mode takes over the PHP hub's database as it is, without a migration.
- SQLite mode imports the PHP hub's database once and never writes to it.
- Each edge node continues its change stream at the position the PHP hub stored for it.
- The hub's RRD files of Icinga performance data stay in place.
- An edge node holds a certificate of the hub's CA before it links to the Rust hub, since the hub
  link accepts no transition mode.

The defects of the PHP hub listed under *Problem* are not copied.

## Goals served

- G-4, G-7, G-9, G-10.
- Q-1: "changes per second in the central database", met in SQLite mode and in MySQL mode against
  the PHP baseline of 19,169 changes per second, measured on 2026-11-29. The two hubs are measured
  "back to back in one quiet window". The maintainer decided on 2026-11-30 that the judgement is
  strict: a figure below the PHP baseline is a finding the plan must resolve, not a tolerance.
- Q-2: "the release binaries build statically for x86_64 and aarch64 Linux with musl, link no
  shared library, and only the crates `ring` and `libsqlite3-sys` compile C code", for `imedge`
  and `imedge-hub`, the hub with and without the MySQL mode.
- Q-3: "a peer is accepted only with a certificate of a trusted CA that carries the expected node
  identity, and administrative calls require the admin role in that certificate." The hub link
  accepts nothing else from its first ticket, and the hub's CA issues that identity and those
  roles.
- Q-4: "SNMP credentials never appear in logs, are never stored in plain text on an edge node or
  on a hub in SQLite mode, and, once an operator names the allowed networks of a node, are sent to
  no address outside them. A hub in MySQL mode keeps them in the PHP hub's database, which Icinga
  Web 2 writes in plain text."
- Q-5: "the compatibility contract suite, recorded against the PHP node, passes against the Rust
  node in every release until the hub has switched in step 2." The hub's local socket in MySQL
  mode passes it, except for the deviations its ticket lists with their reasons.
- Q-6: "a hub serves 100 edge nodes and stores 1,000 changes per second in the central database",
  in both modes.

## User stories

1. As an operator, I want a hub program of its own, so that an edge host never carries hub code
   or database credentials.
2. As an operator without Icinga Web 2, I want the hub on an embedded database, so that I run no
   database server.
3. As an operator, I want a backup of the hub's database while it runs, so that I restore it
   after a fault.
4. As an operator, I want my Rust edge nodes to link to the hub over a protocol with a schema, so
   that hub and edge nodes update apart.
5. As an operator, I want the hub to register each edge node by UUID and name, and to refuse a
   name another node holds, so that every node is known once.
6. As an operator, I want the hub to write each node's change stream into the central database,
   so that the hub holds the inventory of all edge nodes.
7. As an operator, I want a node's change stream to stop on an entry the hub cannot write, with
   the error stored, and to flow on once I clear it, so that I see and repair a fault.
8. As an operator, I want the hub to continue every change stream at its stored position after a
   restart of either side, so that no change is lost or written twice.
9. As an operator, I want the hub to store at least as many changes per second as the PHP hub, so
   that 100 edge nodes fit one hub.
10. As an integrator, I want a REST interface with an OpenAPI document, so that Grafana and
    scripts read and write IMEdge without Icinga Web 2.
11. As a tenant, I want a token that reaches only my own data, so that my data stays apart from
    other tenants.
12. As an operator, I want to store targets and credentials over REST, encrypted on the hub, so
    that I manage them without the PHP hub's database.
13. As an operator, I want each edge node to receive only the targets and credentials of its
    assignment and tenant, each secret sealed to that node, so that a compromised edge host or a
    misrouted message exposes little.
14. As an integrator, I want to read measurements, graphs, and discovery results of edge nodes
    through the hub, so that a Grafana dashboard shows my devices.
15. As an operator, I want the Icinga performance data in RRD files on the hub, as the metrics
    feature keeps them, so that my graphs go on.
16. As an operator, I want to export the measurements to ClickHouse, so that I analyse them over
    long periods.
17. As an operator, I want to see the SNMP traps of a target in Icinga and over REST, so that I
    react to events between polls.
18. As an operator, I want node certificates with UUID and roles from the hub's CA, so that a
    certificate alone grants no control.
19. As an operator, I want a new node to enroll with a one-time token, so that I hand out no key.
20. As an operator with Icinga Web 2, I want a hub that runs on the PHP hub's database with the
    schema unchanged, so that Icinga Web 2 keeps working until its module moves to REST.
21. As an Icinga Web 2 user, I want the views, graphs, and forms to work through the Rust hub, so
    that I notice no change.
22. As an operator, I want a second hub on the same database to be refused, so that two hubs
    never write one database at once.
23. As an operator, I want to import the PHP hub's database into the SQLite database with one
    command, so that I keep my inventory, targets, and tenants.
24. As an operator, I want to compare the Rust hub with the PHP hub in shadow operation, so that I
    trust the result before I switch.
25. As an operator, I want to switch the hub in one maintenance window and to roll it back until I
    accept it, so that a failed switch costs little.

## Implementation decisions

- **Composition.** The hub is a composition crate of its own that builds the program
  `imedge-hub` (ARC-roles-by-composition §5). The Cargo features of the roles hub and all-in-one
  go from the edge's composition crate. An all-in-one host runs both programs as two services
  (ARC-roles-by-composition §3). The edge's program refuses a configuration of the role hub,
  naming `imedge-hub`, and of the role all-in-one, naming both programs. Neither composition crate
  depends on the other or on an adapter only the other wires.
- **Migration of a PHP node.** Until the switch of the hub, the edge's migration of a PHP node
  refuses a PHP node with a hub-only feature, naming `imedge-hub`. The switch ticket teaches the
  hub's program to import the hub's part of such a node.
- **Default path first.** By the maintainer's decision of 2026-11-30, the default hub comes first:
  the program, the SQLite store, the hub link, and the REST interface. The MySQL mode for today's
  Icinga Web 2 follows as the second implementation of the same ports, behind a Cargo feature that
  is off by default (DAT-hub-optionally-on-php-mysql §1). The store setting chooses between them,
  SQLite by default. A hub built without the feature refuses the setting MySQL, naming the
  feature.
- **Ports.** The application crate holds the inventory repository and the configuration source as
  ports, in the words of the domain. The SQLite adapter implements them first, the MySQL adapter
  second. The registration, the ingest of change streams, and the distribution of configuration
  are use cases of the application crate, the same for both stores.
- **Hub link.** The hub and each Rust edge node speak the hub link of API-hub-node-protocol, on
  the crates OPS-hub-link-crates-chosen chooses. A shared crate holds its schema, framing, and
  version rules; one adapter holds the edge node's side, and one the hub's. Each edge node opens
  its links directly to its hubs; no node passes a message on. The hub link accepts no transition
  mode.
- **Registration.** The hub registers a node by UUID and name at the start of its stream. It keeps
  a known UUID as it is, skips a node whose name holds `/`, and refuses a name another node holds,
  compared without regard to case. The hub refuses a hello whose node UUID differs from the
  certificate's. One slow peer does not stall the listener.
- **Ingest.** The hub follows each registered node's change stream over the hub link. These facts
  of the PHP hub and of the interrupted work on the SQLite store, which serves for facts only and
  is unreviewed, hold in both modes:
  - one writer writes the entries of all nodes in batched transactions, each with the new
    position and error of every node it touches;
  - the entries of one node keep their order, and an entry at or below the stored position is
    dropped, so that a restart writes nothing twice;
  - an entry the hub cannot write stops that node's stream and stores the error; the hub looks
    every 12 seconds whether an operator cleared it;
  - the dependencies among the records of RRD files order their entries.
  The bounds of a read, its wait, and the retention on the edge node are those of
  API-hub-node-protocol §7. The hub acknowledges only a position it has committed durably; in
  SQLite mode the writer syncs each commit to disk (DAT-central-store-own-schema §19).
- **Tenants.** A node, a target, or a credential without a tenant belongs to one shared default
  tenant, by the maintainer's decision of 2026-11-30. A node without a tenant receives only targets
  and credentials without a tenant. A node of a tenant receives none without a tenant. A REST
  token of the default tenant reads the rows without a tenant. By the maintainer's decisions of
  2026-12-01:
  - The five default lifecycles and the three default environments are shared, not of the default
    tenant. Every tenant sees and references them, read-only. Only the hub's administrator creates
    and changes shared lifecycles and environments, with the hub's command. A token of the default
    tenant creates only lifecycles and environments of its own
    ([API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md)). A tenant's
    own lifecycles and environments stay apart by tenant.
  - No access crosses tenants over REST. Every token is bound to exactly one tenant. Only the hub's
    command over the admin socket manages tenants and tokens, and only it moves a node to another
    tenant, not REST
    ([API-versioned-rest-management §5](../../adr/API-versioned-rest-management.md)).
  - Each access of the module across tenants is a named gap with its reason, accepted as a class,
    not one by one
    ([API-versioned-rest-management §10](../../adr/API-versioned-rest-management.md)). Every other
    gap still needs the maintainer's acceptance.
  - An RRD file that never had a target as its parent, such as one of Icinga performance data
    of a host that matches no target, belongs to the default tenant. A file stays when its target
    is deleted, so the decision covers no file whose target belonged to another tenant. The hub
    records a file's tenant when the file is first reported and keeps it afterwards: the tenant of
    its target at that time. For a file without a target, only the hub's own receivers record the
    default tenant, where they create the file for a host that matches no target. A file without
    a target that a node's change stream reports, such as a new file of a deleted target, gets no
    recorded tenant, by the maintainer's decision of 2026-12-01. A file without a target that the
    import or the receivers find from the PHP hub gets the default tenant only where the hub shows
    it never had a target, and no recorded tenant otherwise. No token reaches a file without a
    recorded tenant
    ([API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md)).
- **Distribution.** The hub sends each edge node its whole assignment with a generation, after the
  hello and after every change: a write over REST or by the hub's command that changes what an edge
  node receives, a change in the MySQL database found by a periodic comparison, or a call of Icinga
  Web 2 on the local socket in MySQL mode. Each resource type the selection reads declares the
  distribution hook, so each of its writes passes the point of the distribution
  ([API-versioned-rest-management §22](../../adr/API-versioned-rest-management.md)). The selection
  follows the PHP hub: the targets whose node is the edge node and whose lifecycle enables
  monitoring or discovery, and every credential one of them or a discovery candidate of the node
  uses. The tenant of the node, the target, and the credential must match. Each secret is sealed to
  the node with HPKE. Credentials never reach a log, and the edge node keeps them in memory alone.
- **Credentials at rest.** In SQLite mode the hub encrypts each credential before it writes it,
  in the import and in every write over REST (DAT-central-store-own-schema §11). In MySQL mode the
  credentials stay as Icinga Web 2 writes them.
- **Calls to edge nodes.** The hub calls an edge node only with typed operations of its management
  port; no compat JSON-RPC travels over the hub link. The hub authorises the origin of each call
  before it sends it: the hub itself, the local socket, or a REST token with its tenant.
- **REST.** The REST adapter offers the management port under version 1 of its path, with the
  OpenAPI document generated from the code. Its tokens follow SEC-rest-tokens-per-tenant. The hub's
  command over the admin socket issues and revokes them; no REST operation does. The hub keeps the
  token hashes in its token file, a file of its own in its state directory with mode 0600. The token
  file lies apart from the SQLite database file, so the switch's replacement of the SQLite file
  keeps the tokens. By the maintainer's decision of 2026-12-01, the hub serves REST only in SQLite
  mode; a hub in MySQL mode starts no REST interface and listens on no REST port
  ([API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md)). There Icinga
  Web 2 keeps its direct access to the database and its own Grafana endpoints.
- **Generic resources.** By the maintainer's decision of 2026-12-01, the REST interface is generic
  resources plus a few special operations, with the scope of G-7 unchanged. Each object type of the
  central inventory is a resource description: its fields and their types, the required fields, its
  reference fields, its tenant binding, the token roles that read and write it, its operations, its
  filters, its validation rules, and its extensions
  ([API-versioned-rest-management §13](../../adr/API-versioned-rest-management.md)). The tenant
  binding is one of three: own tenant, through a parent, or shared and read-only for tenants, the
  last only for the reference data and the shared lifecycles and environments
  ([API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md),
  [API-versioned-rest-management §15](../../adr/API-versioned-rest-management.md)). One generic
  core derives from it list with filter and paging, get, create, update, and delete, the tenant
  check, the role check, and the OpenAPI document
  ([API-versioned-rest-management §19](../../adr/API-versioned-rest-management.md)). It derives the
  rules of references for every type: a reference names an object of the token's tenant or a
  shared one, a create takes the token's tenant, an update changes neither tenant nor parent, an
  object of another tenant answers as a missing one, and a list counts only the token's objects
  ([API-versioned-rest-management §17](../../adr/API-versioned-rest-management.md)). A new type is
  a description plus tests, and the router's routes are exactly those the registry derives plus
  those of the special operations
  ([API-versioned-rest-management §20](../../adr/API-versioned-rest-management.md)). The names in a
  description are the interface's own, never the PHP hub's tables or columns.
- **Extensions.** A description may declare write-only fields, which the hub seals before it stores
  them, and the distribution hook
  ([API-versioned-rest-management §21](../../adr/API-versioned-rest-management.md)). Credentials
  and targets are resource types with these extensions, so the isolation tests over the registry
  cover them.
- **Special operations.** Only where more happens than storing and no extension serves
  ([API-versioned-rest-management §23](../../adr/API-versioned-rest-management.md)): measurements
  and the Grafana endpoints of measurements, which read time series; and calls to edge nodes, typed
  actions over the hub link that replace `snmp.*`. Each uses the core's tenant check and role check.
- **Coverage table.** One row per table of the central schema, stating whether the module reads it,
  writes it, or never reaches it, the resource type or special operation that serves each access,
  and the type's tenant binding; and single rows for the special operations, the methods of the
  module's JSON API, its Grafana endpoints, and its calls of the compat RPC
  ([API-versioned-rest-management §8](../../adr/API-versioned-rest-management.md)). Each of the 39
  tables is served by a resource type or a special operation, is never reached by the module with
  the reason, or is a named gap the maintainer accepted
  ([API-versioned-rest-management §9](../../adr/API-versioned-rest-management.md)). Each access
  across tenants is a gap of the class the maintainer accepted on 2026-12-01; one that manages
  tenants or tokens names the hub's command
  ([API-versioned-rest-management §10](../../adr/API-versioned-rest-management.md)). The test of
  the table asserts it, and checks each binding against the tenant column and the parent column of
  its table. The calls `inventory.shipConfig*` are a gap, accepted on 2026-12-01: the hub starts the
  distribution itself after each write that changes what an edge node receives. The table is test
  data beside the compatibility contract, not code of the REST adapter. Until the REST ticket that
  builds a type or an operation lands, the table names that ticket for it
  ([API-versioned-rest-management §12](../../adr/API-versioned-rest-management.md)); the port of
  the module itself is not part of this plan.
- **Icinga ingest.** A receiver reads the performance data spool, and another follows the event
  stream of the Icinga API. Both write to a metric store of the hub through the shared RRD adapter.
  An optional export writes the measurements to ClickHouse over HTTP.
- **Traps.** An edge node receives traps and informs, acknowledges each inform, and keeps the traps
  of each target bounded in its state store. It offers them as the trap stream of the hub link only
  to the hub it follows, and holds them while that hub is unreachable. A hub it does not follow
  reads no traps. An edge node whose followed hub is the PHP hub forwards no trap. The hub sends
  each trap to the Icinga API as an event of the matching host and acknowledges a trap's position
  only once the API took it. It delivers each trap at least once, so each event carries the node
  UUID and the trap's position, by which a consumer drops a duplicate. The hub's own trap store and
  REST hold each trap once.
- **PKI.** The hub holds the CA. New keys and the new CA are ECDSA P-256. Each node certificate of
  that CA carries the node UUID and the roles. An edge node needs such a certificate before it
  links to the Rust hub, so the PKI tickets come before shadow operation. On the edge's peer links
  of the PHP mesh, the RSA CA of the PHP hub stays trusted, and the transition mode stays as
  SEC-mtls-node-identity-roles §6 decides: "on through step 1, while the PHP hub and its CA serve
  Rust edge nodes, and is off by default once the hub has switched and every certificate is
  reissued." An overview lists the certificates still without UUID and roles.
- **MySQL mode.** The MySQL adapter runs no migration and accepts a database at version 14 or 15,
  with or without the tenant column of racks. It keeps the PHP hub's single instance lock: it
  records its process, refreshes the record every 3 seconds, removes stopped records and those not
  refreshed for a minute, and refuses to start while another fresh record exists. The PHP hub of
  the analysed commit checks nothing, so the switch and the runbook stop the PHP hub first and
  check its record. A hub in MySQL mode starts no REST interface.
- **Icinga Web 2 in MySQL mode.** The hub serves the compat RPC on the local socket. A call that
  names an edge node goes on as a typed operation over the hub link. The calls Icinga Web 2 makes
  after it stores a target start the distribution at once.
- **Import.** The import of a PHP hub's database into SQLite needs a MySQL client, so only a build
  with the MySQL mode carries it (DAT-hub-optionally-on-php-mysql §1). The SQLite database it
  writes is the same for either build, so the default build runs on it afterwards.
- **Shadow operation.** A command of the hub's program compares the PHP hub with the Rust hub:
  their databases entity by entity through the repository port, and their RRD files within a
  tolerance. It lives in the hub's program, not in the comparison program of the edge. In shadow
  operation an edge node keeps its peer link to the PHP hub and opens a hub link to the Rust hub.
  It follows the PHP hub's assignment and only compares the Rust hub's
  (API-hub-node-protocol §12). Each hub reads the change stream from its own position. The Rust
  hub reads no trap stream, reads a copy of the performance data spool, and writes RRD files of
  its own. A timer runs the comparison once a day.
- **Switch.** One command switches the hub in either mode, a rollback script takes it back, and
  the runbook in the README names the order and the checks. Every edge node runs Rust before the
  switch. The hub's commands do not reach the edge hosts. On every edge host the runbook runs the
  edge's command `imedge hub follow`, with the Rust hub at the switch and with the PHP hub at a
  rollback, and `imedge hub accept` at the acceptance (API-hub-node-protocol §12, §13). Each edge
  node keeps its peer link to the PHP hub, the transition mode for the PHP hub's certificate, and
  the PHP hub's floor of its change stream until the operator accepts the Rust hub. The runbook
  bounds that time, 7 days by default.
- **Order.** The tickets run one at a time on the `feat/` branch of this plan, in the order of their
  numbers, except that tickets 23 to 25 run after ticket 13 and before ticket 14, and ticket 26
  runs after ticket 20 and before ticket 21. Each names the tickets it builds on as blockers. Where
  a ticket does not build on the one before it in this order, it names that one as a blocker too,
  so that the frontier offers one ticket at a time: 06 names 05, 12 names 11, 23 names 13, 14 names
  25, 16 names 15, 20 names 19, and 26 names 20. The default
  path comes first: the program, the store, the tracer
  of the hub link with the registration, the change streams, their benchmark, the generic core of
  REST with nodes and inventory, the writable types of targets and credentials, the
  distribution, the calls to edge nodes with REST of measurements, the Icinga ingest, the
  ClickHouse export, the traps after REST, the places, racks, and devices, the discovery, the RRD
  files, and the reference data, the mapping of the
  module's JSON API and compat calls, and the PKI. The MySQL mode follows: the database and its
  lock, the change streams, the distribution, and Icinga Web 2 through the local socket. The
  import, the edge's commands of the followed hub and the acceptance, the shadow operation, and the
  switch come last.

## Testing decisions

- Use cases are tested in the application crate with fakes of their ports, as the golden path of
  the node does.
- The SQLite adapter is tested against a database file. The MySQL adapter is tested against
  MariaDB in the Dev Container, with the central schema the baseline benchmark and the contract
  fixture of the PHP hub load.
- The shared crate of the hub link holds its contract tests: the schema compared with the
  descriptor set of every released version, and golden frames decoded and encoded unchanged.
- The program is tested as a process, as the service test of the edge's program does, with the
  hub and edge nodes over TCP and a CA of tests, as the peer-link tests do.
- G-4 is tested by feeding the same change streams to a PHP hub and a Rust hub and comparing the
  rows of their databases, extending the comparison of the rows the PHP hub writes.
- Icinga Web 2 is tested through its stand-up in the Dev Container, driven over HTTP.
- The compatibility contract suite runs against the hub's local socket in MySQL mode.
- Throughput is measured by the baseline benchmark, with the figure of changes per second in the
  central database and a load of 100 change sources.
- Icinga 2 (its performance data spool and its API), ClickHouse, and Grafana run as rootless
  Podman containers that the tests start when they need them; the Dev Container itself stays as
  it is (the maintainer, 2026-11-30). Where a service does not run there, the session says so and
  hands off instead of faking it. Traps come from a simulator.
- Shadow operation and the switch are built and tested against the Dev Container. A real
  environment with a PHP hub, Icinga Web 2, and edge nodes is settled with the maintainer before
  the ticket of shadow operation starts. Until then that ticket runs with the human; once it is
  settled, building the tools may run unattended.
- Every test of an ADR's rule cites it with `Verifies:`.

## Out of scope

- High availability of the hub.
- PHP edge nodes on the Rust hub; the hub switches after the last edge node.
- The port of the Icinga Web 2 module to the REST interface, which a later plan builds; the
  coverage table and its test are in scope.
- Relaying over other nodes; each edge node links to its hubs directly.
- A tunnel of the compat RPC over the hub link.
- Encryption of the credential columns in MySQL mode, which Icinga Web 2 writes in plain text.
- How an edge node keeps credentials across a restart while its hub is unreachable; it keeps them
  in memory alone, as in step 1.
- The InfluxDB streamer of the PHP metrics feature.
- Certificate revocation and the length of certificate validity.
- Further collection techniques and device families.
- Fixes to the PHP hub upstream.

## ADR impact

Accepted ADRs in force that bind this work:

- ARC-roles-by-composition, ARC-hexagonal-ports-adapters, ARC-php-hub-rows-in-adapter,
  ARC-protocol-neutral-scenarios.
- API-mixed-operation-compatible, API-icinga-via-compat-adapter.
- DAT-embedded-store-replaces-redis, DAT-metrics-stay-local-sensor-excepted (until the ADR of
  decision 7 below supersedes it).
- SEC-mtls-node-identity-roles, SEC-no-system-libraries, SEC-collectors-only-read.
- OPS-crates-chosen-per-port, OPS-edges-switch-one-by-one, OPS-rust-stable-cargo,
  OPS-devcontainer-carries-arm64-musl-headers, OPS-claude-code-human-merges.
- The `NUC-` base, NUC-large-work-is-planned, NUC-decisions-are-proposed-then-accepted, and
  NUC-decisions-cite-tests among it.

Proposed ADRs that bind this work too, not yet in force. The maintainer accepted them in substance
on 2026-11-30. Each stays proposed in its status line until the first ticket whose tests cite it
with `Verifies:` lands. That ticket flips the status line to accepted, carrying the maintainer's
recorded acceptance, and the human's merge of the `feat/` branch lands it:

| ADR | The ticket that flips it |
| --- | --- |
| DAT-central-store-own-schema | the hub's own SQLite store (ticket 02) |
| API-hub-node-protocol | the tracer of the hub link (ticket 03) |
| OPS-hub-link-crates-chosen | the tracer of the hub link (ticket 03) |
| SEC-rest-tokens-per-tenant | REST of nodes and inventory (ticket 06) |
| API-versioned-rest-management | REST of nodes and inventory (ticket 06) |
| DAT-hub-optionally-on-php-mysql | the MySQL mode on the PHP hub's database (ticket 16) |

On 2026-12-01 the maintainer decided that REST is built as generic resources plus a few special
operations, and API-versioned-rest-management was revised in place to say so. On the same day the
maintainer decided that the default lifecycles and environments are shared and read-only for
tenants, and that no access crosses tenants over REST, with tenants and tokens managed by the
hub's command alone. The maintainer further decided that only the hub's administrator creates and
changes shared lifecycles and environments, while a token of the default tenant creates its own;
that the gaps across tenants are accepted as a class; that only the hub's command moves a node to
another tenant; that an RRD file that never had a target as its parent belongs to the default
tenant, which leaves a file of another tenant's deleted target to no token of the default tenant;
and that the hub serves REST only in SQLite mode, so a hub in MySQL mode starts no REST interface.
A file that a node's change stream first reports without a target gets no recorded tenant, and no
token reaches it.
The revision carries all of these. Ticket 06 starts after the maintainer has reviewed that
revision; the merge of the plan's pull request to `main` is that review, and ticket 06 stops
before any code without it.

Decisions no ADR in force takes, each needed before the ticket named. By the maintainer's choice
of 2026-11-30, all seven are proposed up front, ahead of ticket 01, as
[SEC-hub-credential-key-in-file](../../adr/SEC-hub-credential-key-in-file.md) (1),
[DAT-icinga-measurements-optionally-to-clickhouse](../../adr/DAT-icinga-measurements-optionally-to-clickhouse.md)
(2), [SEC-hub-ca-one-online-key](../../adr/SEC-hub-ca-one-online-key.md) (3),
[SEC-enrollment-on-hub-link-port](../../adr/SEC-enrollment-on-hub-link-port.md) (4),
[ARC-php-schema-in-shared-crate](../../adr/ARC-php-schema-in-shared-crate.md) (5),
[API-mysql-hub-serves-local-socket](../../adr/API-mysql-hub-serves-local-socket.md) (6), and
[DAT-metrics-local-sensor-value-travels](../../adr/DAT-metrics-local-sensor-value-travels.md) (7).
The session of the ticket named reads its proposed ADR instead of proposing one. The maintainer
reviews the proposal before code is built on it (NUC-decisions-are-proposed-then-accepted §4). It
flips to accepted with the first ticket whose tests cite it.

1. **The key of the credentials at rest on the hub**, before the REST writes of targets and
   credentials (ticket 07): where the key lives, how it is kept apart from the backup and
   restored, and how it is replaced. DAT-central-store-own-schema leaves the key out of scope,
   and OPS-crates-chosen-per-port §10 chooses only the cipher. The catalogue's entry on secrets
   applies.
2. **The ClickHouse export**, before its ticket (ticket 11): where measurements may leave the hub,
   the table format, and the credentials of the export. It is an outbound flow of data that no ADR
   decides; DAT-metrics-stay-local-sensor-excepted keeps measurements on their node.
3. **The private key of the hub's CA**, before the CA ticket (ticket 14): how it lies at rest, how
   it is backed up, and how the hub takes over the PHP hub's CA and certificates at the switch.
   SEC-mtls-node-identity-roles decides the algorithms and the transition, not the custody of the
   key. The switch ticket builds on it. It also decides the hub's own node certificate: the
   maintainer decided on 2026-12-01 that the hub issues it from its own CA when it creates the CA,
   with its node UUID and its roles, and renews it like a node certificate.
4. **The channel of enrollment**, before the enrollment ticket (ticket 15): how a node without a
   certificate reaches the CA with its one-time token. SEC-mtls-node-identity-roles §8 decides the
   token and not the channel, and the hub link requires a certificate.
5. **Where the names of the PHP hub may stand outside the PHP-hub adapter**, before the first
   MySQL-mode ticket (ticket 16). ARC-php-hub-rows-in-adapter §6 lets no crate but that adapter
   name a table or a column of the PHP hub's schema, a method only the hub calls, or a routing
   message or a peer type of the PHP mesh. The hub's MySQL adapter names the tables, and the hub's
   local socket in MySQL mode answers the stream reads of Icinga Web 2 in those tables. An ADR
   that supersedes that clause decides it. API-hub-node-protocol leaves the source of the
   translation into the PHP hub's tables to this decision.
6. **The hub's service account and its local sockets**, before the hub's own SQLite store
   (ticket 02). The maintainer accepted it in substance on 2026-11-30. It decides:
   - the hub's service account `imedge-hub` and its state directory;
   - the hub's admin socket, over which the hub's own commands reach the running hub, and which
     only root and `imedge-hub` may open;
   - which program serves the local socket where both programs run, and whether the hub serves a
     local socket at all in the default mode. The local socket stays at its path, and only one
     program may serve it;
   - the group of the hub's socket: the maintainer decided on 2026-12-01 that it is `imedge-web`,
     which holds only the web server, so that the edge's user `imedge` cannot open it.

   Ticket 02 starts after the maintainer has reviewed this ADR.
   The backup of ticket 02 is the admin socket's first use. Ticket 19 builds the local socket on
   it.
7. **The sensor value over the hub link**, before the change streams over the hub link (ticket 04).
   DAT-metrics-stay-local-sensor-excepted §4 and §7 keep every measurement off the hub but the
   current sensor value in the PHP hub's table.
   DAT-metrics-stay-local-sensor-excepted §5 lets queries of measurements reach the storing node
   through the mesh only. The sensor record carries the current sensor value as a field, and the hub
   link carries the fields of a record. The maintainer decided on 2026-11-30 that an ADR superseding
   it lets the current sensor value travel as a field of the inventory record over the hub link
   too, and no other measurement. That ADR also lets queries of measurements reach the storing node
   over the hub link.

Decisions 5 and 7 each supersede an accepted ADR: decision 5 supersedes ARC-php-hub-rows-in-adapter,
and decision 7 supersedes DAT-metrics-stay-local-sensor-excepted. The maintainer accepted both
decisions in substance on 2026-11-30. For each, the following holds:

- The ADR is proposed up front, and the session of its ticket reads it.
- The maintainer reviews that ADR before code is built on it.
- The ticket's change flips the new ADR's status line to accepted.
- The same change flips the old ADR's status line to superseded by the new ADR and moves the old
  ADR's index row under **Superseded and rejected** (NUC-adrs-are-named-by-category §4, §5).
- The same change moves every `Verifies:` marker and every citation of the old ADR to the new ADR
  (NUC-decisions-cite-tests §6).

So no code works around an accepted ADR when the `feat/` branch merges. A later ticket that names
the old ADR must read and cite the new ADR in its place.

The protocol between the Rust hub and Rust edge nodes is taken by API-hub-node-protocol. No ADR
is needed for where the token hashes lie, which SEC-rest-tokens-per-tenant leaves open; the REST
ticket records it in the architecture overview.
