# API-versioned-rest-management: The management port is offered as a versioned REST interface for every client, Icinga Web 2 included

- **Status:** 🟢 accepted
- **Date:** 2026-12-01
- **Deciders:** Project maintainer
- **Applies to:** the REST adapter and the management port

## Context

G-7 asks that a client reads nodes, inventory, metrics, and discovery results over REST, and
performs every read and write of today's Icinga Web 2 module except the accepted gaps, without
Icinga, SQL, or Redis terms in the interface. Third parties use JSON endpoints of the Icinga Web 2
module today, such as its Grafana endpoints. The module itself reads and writes the PHP hub's
MySQL database directly and calls nodes through the compat RPC on the local socket.

The hub's interface to the outside is generic, so that Grafana and Icinga Web 2 both use it. A
hub in SQLite mode does not depend on Icinga Web 2 and keeps the central inventory in its central
database, which the module cannot read. Until the module moves to this interface, the MySQL mode
of [DAT-mysql-mode-ends-with-rest](DAT-mysql-mode-ends-with-rest.md) serves it. That move is a
later plan, not part of step 2.

The module reaches the central inventory in the 39 tables of the
[central schema](../../schema/php-hub/central-schema.md): nodes, tenants, lifecycles, targets,
credentials, discovery rules, places, racks, devices, RRD file entries, reference data, and more.
Most of these objects are only stored, read, and filtered per tenant. Few accesses do more than
that: a credential holds secrets, a written target changes what an edge node polls, measurements
are time series on the node that stores them, and a call to an edge node is an action, not a
record. Some tables carry no tenant of their own: the inventory of a target, its health, a device's
place in a rack, and the entries of RRD files take the tenant of the object they belong to. The
reference data, the five default lifecycles, and the three default environments belong to no
tenant.

So the interface is built as generic resources plus a few special operations. Each object type is
described once, and one core derives its operations, its checks, and its OpenAPI document from
that description. The coverage table maps each table of the central schema to an object type, not
each single access to an operation. The module's calls `inventory.shipConfig*` are a gap, since
the hub starts the distribution itself after each write that changes it.

Tenants are kept apart this way:

- The five default lifecycles and the three default environments are shared. Every tenant sees
  and references them, read-only. Only the hub's administrator creates and changes shared
  lifecycles and environments, with the hub's command. A token of the default tenant creates only
  lifecycles and environments of its own. A tenant's own lifecycles and environments stay apart by
  tenant.
- No access crosses tenants over REST. Every token is bound to exactly one tenant. Only the hub's
  command over the admin socket manages tenants and tokens, so tokens are no REST operation.
- Each access of the module across tenants is a named gap with its reason. The maintainer accepts
  these gaps as a class, not one by one. Every other gap still needs the maintainer's acceptance.
- Only the hub's command over the admin socket moves a node to another tenant, not REST.
- An RRD file that never had a target as its parent belongs to the default tenant. Such a file
  comes, for example, from Icinga performance data of an Icinga host that matches no target.

The table of RRD files has no foreign key to targets, and a file stays when its target is deleted
or when the match of its Icinga host stops matching. Its parent field then names no target, like
the field of a file that never had one. The default tenant takes the second kind only. A file
whose target belonged to another tenant must not fall to the default tenant.

A change stream can report a new file of a target that the hub has already deleted. An edge node
keeps the entries of its change stream while its hub is unreachable and sends them later
([API-hub-link-protocol §8](API-hub-link-protocol.md)). The distribution
after a delete is asynchronous, too, so the node may poll the target once more and create a file.
Such a file names the deleted target and finds none. So only the hub's own receivers know that a
file without a target never had one. A file without a target that a change stream reports
therefore gets no recorded tenant, so no token reaches it.

The hub serves the REST interface only in SQLite mode. A hub in MySQL mode starts no REST
interface. There Icinga Web 2 keeps its direct access to the database and its own Grafana
endpoints. The MySQL schema stays unchanged, so it records neither the tenant of an RRD file nor
which lifecycles and environments without a tenant are shared.

## Decision

We will offer the management port as a REST interface under `/api/v1`, built as generic
resources plus a few special operations. That interface serves every client of the hub: Grafana,
scripts, and the Icinga Web 2 module.

**The interface**

1. The REST adapter must call only the management port.
2. The REST interface must name no SQL table, no Redis position, and no Icinga term.
3. The hub must bind every token to exactly one tenant. The REST adapter must take the tenant of
   a request from its token alone.
4. A request must reach only the objects that the tenant binding of their type (clause 14) lets
   its token's tenant reach. A request must not read or write data of another tenant.
5. Only the hub's command over the admin socket may create, change, or delete a tenant or a token.
   Only that command may move a node to another tenant. The REST interface must not offer such an
   operation.
6. The build must generate the OpenAPI document from the code.
7. A breaking change must raise the version in the path.

**The coverage of today's module**

8. The interface must cover each read and each write of today's Icinga Web 2 module. These are
   its accesses to the PHP hub's MySQL database, the methods of its JSON API, its Grafana
   endpoints, and its calls of the compat RPC. A coverage table lists them:
   - one row per table of the central schema. The row states whether the module reads the table,
     writes it, both, or never reaches it. It names the resource type, with its operations, or
     the special operation that serves each read and each write;
   - the row names the tenant binding of the type that maps the table;
   - for the binding through a parent, the row names the column that names the parent;
   - one row per special operation that serves an access;
   - one row per method of the JSON API, per Grafana endpoint, and per call of the compat RPC.
     Each such row names the resource type with the operation or the filter that answers it, or
     the special operation that replaces it.
9. Each table of the central schema must fall into one of these categories:
   - a table whose every access of the module a resource type or a special operation serves;
   - a table the module never reaches, with the reason. This category needs no acceptance;
   - a named gap with its reason, which the maintainer must accept, by itself or as the class of
     clause 10.
10. Each access of the module that the interface does not cover must be named as a gap with its
    reason. Each access of the module across tenants must be named as such a gap. An access is
    across tenants when one access reads or writes the objects or the records of more than one
    tenant. Where the access manages tenants or tokens, its row must name the hub's command that
    serves it. The gaps across
    tenants form one class, which the maintainer accepted on 2026-12-01. A row of that class must
    name the class and is an accepted gap. The maintainer must accept each other gap by itself.
11. For each Grafana endpoint of the module, the interface must offer a resource type or a special
    operation. It must return the same data in the interface's own shape.
12. Until its resource type or special operation exists, a row of the coverage table may name the
    open ticket of a plan that builds it. Once that ticket's file is gone, the row must name a
    resource type, a special operation, a reason, or an accepted gap.

**Resource types**

13. Each object type of the central inventory must be described once, in a resource description.
    The description names:
    - its fields, the type of each, and which fields are required;
    - its reference fields, and the resource type each one names;
    - its tenant binding, one of clause 14;
    - the token role that reads it and the token role that writes it;
    - which generic operations it offers;
    - its filters;
    - its validation rules;
    - its extensions of clause 21, if any.
14. The tenant binding of a resource type must be one of these:
    - **own tenant:** each object carries its tenant. A token reaches only the objects of its
      tenant. An object without a tenant belongs to the default tenant;
    - **through a parent:** the object carries no tenant. One reference field names its parent, an
      object of a type bound to a tenant. The object's tenant is its parent's;
    - **shared, read-only for tenants:** every token reads the objects and references them. No
      token writes them. Only the hub's administrator changes them, with the hub's command.

    A type is bound to a tenant when it is bound to its own tenant or through a parent. A type may
    bind the objects of clause 15 as shared and its other objects to their own tenant.

    The type of RRD files is bound through its target as parent, with these rules:
    - Only the type of RRD files may hold objects whose parent field names no target.
    - An RRD file that never had a target as its parent belongs to the default tenant.
    - The hub must record the tenant of an RRD file when the file is first reported. A change
      stream, the hub's own receivers, or the import of a PHP hub's database report a file.
    - A file whose target exists at that time gets the tenant of that target.
    - A file without a target that the hub's own receivers create for an Icinga host that matches
      no target gets the default tenant.
    - A file without a target that a node's change stream reports gets no recorded tenant.
    - Some files without a target existed before the hub first learned of them. The import finds
      such files, and so do the hub's receivers in the files of the PHP hub. Such a file gets the
      default tenant only if the hub shows that it never had a target. Otherwise it gets no
      recorded tenant.
    - The hub must keep the recorded tenant when the target is deleted and when the match of an
      Icinga host stops matching. The recorded tenant decides which token reaches the file.
    - No token may reach a file without a recorded tenant.
    - A token of the default tenant must never reach an RRD file whose target belonged to another
      tenant.
15. Only these objects may use the shared binding:
    - the reference data;
    - the shared lifecycles and environments: the five default lifecycles, the three default
      environments, and those the hub's administrator creates with the hub's command.
    A lifecycle or an environment that a token of the default tenant creates must belong to the
    default tenant. It must not be shared.
16. A table of the central schema that a resource type maps must fit the type's tenant binding.
    A table with a tenant column must map to a type of its own tenant. A table without one must
    map to one of these:
    - a type bound through a parent;
    - a field of a type bound to a tenant, through a parent included, as clause 14 says;
    - a type that clause 15 lets use the shared binding.

    The row of a table that maps to a field must name the owning type. It must also name the
    column that links the table to that type's table. That column may stand in one of these:
    - the owning type's table;
    - the table itself;
    - a further table that maps to a field of the same type.
17. The generic core must derive these rules for every resource type:
    - a reference field must name an object of the token's tenant or a shared object;
    - an update must write only the fields the request names;
    - a create must check each reference field it sets. An update must check only the reference
      fields it writes, not the references it leaves as stored;
    - a created object must take the tenant of the token;
    - an update must never change the tenant or the parent of an object;
    - an object of another tenant must answer exactly as a missing object;
    - a refused reference to an object of another tenant must answer exactly as a reference to a
      missing object;
    - the counts and the totals of a list must cover only the objects the token reaches.
18. The names in a resource description must be the interface's own. A description must not name
    a table or a column of the PHP hub's schema.
19. The generic core of the REST adapter must derive these from each resource description:
    - list with filter and paging, get, create, update, and delete, as far as the description
      offers them;
    - the tenant check and the role check of each of them, with the rules of clause 17;
    - the validation of each write;
    - the extensions the description declares;
    - the part of the OpenAPI document that describes the type.
20. A new object type must be added as a resource description with its tests. The REST adapter
    must not hand-write a list, get, create, update, or delete for one object type. The routes of
    the REST adapter must equal those the core derives from the registry plus those of clause 23.

**Extensions and special operations**

21. A resource description may declare these extensions, which the generic core carries out:
    - **write-only fields:** a client may write the field, and no response, list, or error returns
      it. Before it stores such a field, the hub must seal it as
      [DAT-central-store-own-schema §11](DAT-central-store-own-schema.md) decides;
    - **distribution hook:** the core must pass each committed write of the type to the point
      that starts the distribution of configuration to the edge nodes. A refused write must not
      reach it.
22. Each write that changes what an edge node receives must pass the point of the distribution.
    These include writes of:
    - targets, their node, their credential, their lifecycle, and their environment;
    - credentials;
    - the flags of a lifecycle that enable monitoring and discovery;
    - the tenant of a node;
    - discovery candidates;
    - whatever else the configuration source reads.
    So each resource type that the configuration source reads must declare the distribution hook.
    A write of the hub's command that changes what an edge node receives must pass the same point.
23. The interface may offer a special operation only where more happens than storing and no
    extension of clause 21 serves. The special operations are these:
    - **measurements and the Grafana endpoints:** reads of time series from a metric store;
    - **calls to edge nodes:** typed actions over the hub link, which replace the module's calls
      `snmp.*`.
24. A further extension or a further special operation needs a revision of this ADR.
25. A special operation must use the tenant check and the role check of the generic core.

**The store**

26. The hub must serve the REST interface only in SQLite mode, on the hub's own store of
    [DAT-central-store-own-schema](DAT-central-store-own-schema.md). A hub in the MySQL mode of
    [DAT-mysql-mode-ends-with-rest](DAT-mysql-mode-ends-with-rest.md) must start no REST
    interface and must listen on no REST port.

**Out of scope:**

- the authentication method, which
  [SEC-rest-tls-and-tenant-tokens](SEC-rest-tls-and-tenant-tokens.md) decides;
- the port of the Icinga Web 2 module to this interface, which a later plan builds;
- the protocol between the hub and its nodes;
- the hub's command, which manages tenants and tokens outside this interface.

## Latitude

- How the code states a resource description, as data, as a trait, or by a macro, needs no ADR.
- The syntax of filters and paging needs no ADR, if the OpenAPI document describes it.
- How the hub tells a shared lifecycle or environment from one of the default tenant needs no ADR.
  REST runs only in SQLite mode (clause 26), so the hub's own schema may record it.
- Where the hub's own schema records the tenant of an RRD file needs no ADR.
  [DAT-central-store-own-schema §7](DAT-central-store-own-schema.md) keeps the columns of the PHP
  hub and does not forbid this one.
- How the hub shows that an RRD file never had a target needs no ADR, if the test of clause 14
  holds. One way is the names of the Icinga hosts its receivers wrote the file for.

## Alternatives considered

- **gRPC** — less reachable for Grafana, scripts, and the PHP code of Icinga Web 2.
- **Only the compat RPC** — keeps PHP-era terms in every client.
- **Icinga Web 2 keeps its direct database access for good** — it ties the hub to the MySQL
  schema of the PHP project and leaves two interfaces side by side.
- **A second interface for Icinga Web 2 only** — two contracts to keep in step for the same data.
- **Hand-written operations for each access of the module** — each of about 40 object types gets
  its own handlers, its own tenant check, its own role check, and its own validation. One
  forgotten check in one handler leaks data across tenants. The work grows with every access, and
  the OpenAPI document drifts from handlers written by hand.
- **Generic resources only, without extensions or special operations** — sealed secrets, the
  distribution after a write, time series, and calls to edge nodes are not storage. A generic
  create of a credential would return its secret, and a generic write of a target would start no
  distribution.
- **Credentials and targets as hand-written special operations** — their list, get, and write
  would stand outside the registry, so its isolation tests would miss them. An extension of the
  description keeps them in the registry.
- **A free tenant binding per description** — a type that declares itself shared, or that names
  no binding, escapes the isolation tests. The closed list of clause 14 and its check against the
  central schema close that gap.
- **Tenants and tokens over REST** — a token of one tenant would manage another tenant's tokens,
  or a token of the default tenant would mint one for any tenant.
- **A scope across tenants for a token** — the module reads across tenants today. No REST access
  crosses tenants (clause 4).
- **An acceptance of each gap across tenants by itself** — every such gap has the same reason, the
  rule that no REST access crosses tenants, so the maintainer accepts them as a class.
- **A move of a node between tenants over REST** — a token of one tenant would hand a node to a
  tenant it cannot see.
- **No lifecycle or environment created by a token of the default tenant** — it would hold while
  an object of these types without a tenant counted as shared. A token of the default tenant
  creates objects of its own instead (clause 15).
- **RRD files without a target reached by no token** — the measurements of an Icinga host that
  matches no target would be stored and never served.
- **Every RRD file whose parent field names no target to the default tenant** — a file stays when
  its target is deleted, so a file of another tenant's deleted target would fall to the default
  tenant, and with it that target's history. Only files that never had a target belong to the
  default tenant.
- **The default tenant for every file first reported without a target** — a node's change stream
  can report a new file of a target already deleted, so such a file of another tenant would fall
  to the default tenant.
- **The tenant of the reporting node for a file a change stream reports without a target** — a
  node of a tenant polls only that tenant's targets. But a node that the hub's command moved to
  another tenant may still send entries of its old tenant. Closing that needs a record of each
  move.
- **REST in MySQL mode too** — the unchanged MySQL schema records neither the tenant of an RRD
  file nor which lifecycles and environments without a tenant are shared. The isolation would
  then rest on a second adapter and its own tests.
- **A generic query endpoint over the store** — exposes the store's tables and columns to the
  client, against clause 2.

## Sources / Prior art

- [axum](https://docs.rs/axum), [utoipa](https://docs.rs/utoipa)
- `icingaweb2-module-imedge` at the analysed commit: its database access, its forms, its CLI
  commands, and its calls of the compat RPC
- [Target architecture](../reference/de/zielarchitektur.md)

## Consequences

- Positive: one interface serves Grafana, scripts, and Icinga Web 2; the hub's store stays its own.
- Positive: the MySQL mode becomes a bridge for today's module, not a permanent second interface.
- Positive: one core serves every object type. The tenant check, the role check, the rules of
  references, and the validation stand in one place, and a new type is a description plus its
  tests.
- Positive: targets and credentials stay in the registry, so its isolation tests cover them.
- Positive: the OpenAPI document of the resource types follows from the descriptions, so it cannot
  drift from the code. The special operations describe their part by hand, and their tests keep it
  in step.
- Positive: the coverage table holds one row per table and a few single rows.
- Positive: the gaps across tenants need no acceptance one by one.
- Negative / trade-offs: the interface must also write, since the module stores targets and
  credentials through its forms.
- Negative / trade-offs: a defect in the generic core hits every object type at once.
- Negative / trade-offs: the description must express every validation rule the module applies.
  A rule it cannot express needs the description to grow, or an extension or a special operation
  and a revision of this ADR.
- Negative / trade-offs: the module's later port maps its forms onto resources; a form that
  writes several tables at once becomes several requests.
- Negative / trade-offs: the module's calls `inventory.shipConfig*` have no counterpart; a client
  cannot ask for a distribution, it follows from each write that changes what an edge node
  receives.
- Negative / trade-offs: the module's accesses across tenants have no REST counterpart. An
  operator manages tenants and tokens and moves nodes between tenants with the hub's command, and
  a client reads each tenant with that tenant's token.
- Negative / trade-offs: neither a shared lifecycle nor one of the default tenant names a tenant
  in the PHP hub's schema, so the hub's own schema must tell the two apart.
- Negative / trade-offs: a token of the default tenant reads every RRD file that never had a
  target, the files of Icinga hosts that match no target among them.
- Negative / trade-offs: the hub's own schema carries the recorded tenant of each RRD file, a
  column the PHP hub lacks. A file without a recorded tenant is reached by no token, so its
  measurements are stored and not served. These are the files the import or the receivers find
  without a target that the hub cannot show never had one. They also include every file without a
  target that a node's change stream reports, such as a new file of a deleted target.
- Negative / trade-offs: an update checks only the references it writes. An object that keeps a
  stored reference to an object without a tenant, such as one imported from the PHP hub, still
  takes updates of its other fields.
- Negative / trade-offs: until the module moves, installations with Icinga Web 2 run the MySQL
  mode, which serves no REST interface. Grafana and scripts there keep the module's own
  endpoints.
- Follow-ups: the port of the Icinga Web 2 module.

## Enforcement

Tests of the REST adapter cite this ADR with `Verifies:`. They assert:

- the generated OpenAPI document contains no forbidden term;
- the names of every resource description contain no table name of the central schema;
- the routes of the REST adapter equal the routes the core derives from the registry plus the
  routes of the special operations of clause 23;
- the REST interface offers no route that creates, changes, or deletes a tenant or a token, and
  none that moves a node to another tenant;
- for every registered resource type, a token of one tenant gets, updates, or deletes no object of
  another tenant;
- for every registered resource type, a list holds no object of another tenant and counts none;
- such a refused request answers exactly as one for a missing object;
- for every registered resource type with a reference field, a write that names an object of
  another tenant is refused, and nothing changes;
- that refusal answers exactly as one for a reference to a missing object;
- for every registered resource type with a reference field, a stored reference may name an
  object without a tenant. An update that does not name that field then succeeds and leaves the
  field as stored;
- for every registered resource type, a create takes the token's tenant, and an update that names
  another tenant or another parent changes neither;
- in the hub's registry, only the types of clause 15 declare the shared binding. The tests of
  the generic core may build a registry of their own, which this check exempts;
- a token's write of a shared object is refused;
- a lifecycle or an environment that a token of the default tenant creates is not shared;
- no token of another tenant reaches such a lifecycle or environment;
- an RRD file that never had a target is reached by a token of the default tenant and by no token
  of another tenant;
- no token of the default tenant reaches an RRD file whose target of another tenant was deleted.
  The same holds when the file's Icinga host stopped matching such a target;
- a token of that other tenant still reaches such a file;
- a target of another tenant is deleted, and its node's change stream then first reports an RRD
  file of it. No token reaches that file;
- no token reaches a file without a recorded tenant;
- the import and the receivers may find a file without a target. They record the default tenant
  for it only where the hub shows that the file never had one;
- for every registered resource type, a token without the role the description names is refused;
- for every registered resource type, a write that breaks a validation rule of its description is
  refused, and nothing changes;
- for every write-only field, no response, list, or error holds its value;
- for every type with the distribution hook, each committed write reaches the point of the
  distribution once;
- a refused write reaches that point not at all;
- the resource types that declare the distribution hook are exactly the types the configuration
  source reads;
- each special operation refuses a token of another tenant and a token without its role.

Tests of the hub's command cite this ADR with `Verifies:`. They assert that each write of the
command that changes what an edge node receives reaches the point of the distribution once.

Tests of the hub's program cite this ADR with `Verifies:`. They assert that a hub in MySQL mode
starts no REST interface and listens on no REST port.

The tests of the generic core iterate over the registry of resource types, so a new type is
covered without a new test of isolation.

A test reads the coverage table and the central schema. It fails:

- for a table of the central schema without a row;
- for a table without a resource type, a special operation, the reason why the module never
  reaches it, a named gap, or an open ticket;
- for a table the module writes whose row names neither a type that offers a write nor a special
  operation that writes;
- for a table with a tenant column whose type is not bound to its own tenant;
- for a table without a tenant column that maps to a type, not to a field, bound to its own
  tenant;
- for a table that maps to a type bound through a parent and lacks the parent column its row
  names;
- for a table that maps to a field of a type not bound to a tenant;
- for a table that maps to a field whose row names a linking column the central schema lacks;
- for a linking column that leads neither to the owning type's table nor to a table that maps to
  a field of the same type;
- for a shared binding that clause 15 does not allow;
- for a method of the JSON API, a Grafana endpoint, or a call of the compat RPC without a row;
- for a row in the class of gaps across tenants of clause 10 whose access stays in one tenant.
  The recorded accesses of the module show this;
- for a row in that class whose access reaches only tables without tenants. Such a table is not
  the table of tenants and has no tenant column. It is bound through no parent, and it maps to no
  field of a type bound to a tenant;
- for a row that names no resource type, no special operation, no accepted gap, and no open
  ticket;
- for a row that names a ticket whose file is gone and no resource type, special operation, table
  the module never reaches, or accepted gap.

The tests that cite this ADR stand in these files:

- `crates/imedge-adapter-rest/tests/`: `actions.rs`, `classification.rs`, `extensions.rs`,
  `interface.rs`, `isolation.rs`, `places.rs`, and `special.rs`; and the unit tests of
  `src/core.rs` and `src/special.rs` of that crate;
- `crates/imedge-adapter-sqlite/tests/`: `classification.rs`, `credentials.rs`,
  `metric_files.rs`, `places.rs`, `streams.rs`, `tenant_keys.rs`, and `traps.rs`; and the unit
  tests of `src/lib.rs`, `src/configuration.rs`, and `src/resources/files.rs` of that crate;
- `crates/imedge-hub/tests/`: `calls.rs`, `classification.rs`, `credentials.rs`, `icinga.rs`,
  `import.rs`, `mysql.rs`, `places.rs`, `rest.rs`, and `traps.rs`; and the unit tests of
  `src/config.rs` of that crate;
- the unit tests of `crates/imedge-app/src/calls.rs`, `src/performance.rs`, and
  `src/trap_forwarding.rs`;
- `crates/imedge-adapter-admin/tests/admin.rs`;
- `crates/imedge-adapter-rrd/tests/store.rs`;
- `crates/imedge-contract-tests/tests/coverage.rs`, the test of the coverage table.

**Not mechanically decidable:** that a resource description names no column of the PHP hub's
schema (clause 18). Columns such as `label` are ordinary words, so a search finds false matches.
A review of each change to the REST adapter judges it.
