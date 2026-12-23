# Glossary — IMEdge Node (Rust)

> The **vocabulary** of this project: the terms everyone, humans and agents alike, uses in code,
> comments, documentation, and ADRs. What an entry holds, and who adds it when, is
> [NUC-documents-are-fixed §5](adr/NUC-documents-are-fixed.md).

One term per concept, only terms specific to this domain.

List each synonym under _Avoid:_ as one to three words, without prose around them. A synonym
inside a longer term of this glossary, such as "shape" in **Node shape**, is no synonym there.

- **Node** — One running IMEdge program on one host, identified by a UUID and a name.
  _Avoid:_ datanode, daemon.
- **Node role** — The set of adapters a node runs: edge or hub, each by a program of its own. An
  all-in-one host runs both programs, each as a service of its own.
  _Avoid:_ node type.
- **Edge node** — A node close to the devices that polls and receives data, keeps measurements
  locally, and forwards inventory changes.
  _Avoid:_ satellite, poller.
- **Hub node** — A node that keeps the central inventory, distributes configuration, and
  connects Icinga.
  _Avoid:_ master, central node.
- **Port** — A trait of the application crate through which a use case reaches something outside
  the domain, such as the service manager.
- **Adapter** — A crate `imedge-adapter-<name>` that implements one or more ports for one
  technology.
- **Protocol crate** — A crate of this workspace that holds the client or receiving side of one
  network protocol toward monitored devices, SNMP, ICMP, or TCP, with types of its own, and that
  this node and the discovery solution share. _Avoid:_ shared adapter, protocol library.
- **Discovery solution** — The maintainer's separate project of network and host inventory,
  topology, and allowed communication, whose core knows no protocol and no vendor; it uses the
  protocol crates. _Avoid:_ discovery project, inventory solution.
- **Composition root** — The crate of a node role that wires adapters to ports and builds its
  program: `imedge-node` with `imedge` for the edge, `imedge-hub` with `imedge-hub` for the hub.
- **Composition crate** — The name the ADRs of the roles give the **Composition root** of a role.
- **PHP feature** — A part of the PHP node that its configuration enables, such as snmp, metrics,
  or inventory; the import keeps the settings of each under `[features.<name>]`. Not a Cargo
  feature, which selects what a build of a composition root carries.
- **Mesh** — The network of nodes connected by peer links, with routing across several hops.
- **Peer link** — An mTLS connection between two nodes of the PHP mesh that carries remote
  procedure calls in JSON-RPC over netstrings. Not a hub link.
  _Avoid:_ RPC connection.
- **Hub link** — The mTLS connection that a Rust edge node opens to a Rust hub, carrying versioned
  Protocol Buffers messages of its own. Not a peer link.
- **Sealing key** — The key pair an edge node generates for each hello on a hub link and holds in
  memory only; the hub seals each secret of a credential to its public key with HPKE.
- **Origin** — Whom a call of the hub to an edge node is made for: the hub itself, the local
  socket, or a REST token, with its tenant and an identifier that holds no secret.
- **Health report** — What an edge node tells its hub of itself when asked: its version, the fill
  of its buffers, and the state of its metric stores.
- **Node certificate** — The X.509 certificate of a node, carrying its UUID and its roles.
- **Certificate role** — A permission in a node certificate: peer, control, or admin.
  _Avoid:_ permission extension.
- **Node key** — The private key of a node certificate, which names a node; the key of the hub's
  REST certificate is none.
- **Enrollment** — The first issue of a node certificate of the hub's CA against an enrollment
  token, over the hub link's port without a client certificate.
- **Enrollment token** — The one-time token an operator issues at the hub for one enrollment:
  it names the tenant, the roles, and optionally the node, expires, carries the fingerprint of
  the hub's CA, and works once. Not an API token.
- **Renewal** — The issue of a node certificate of the hub's CA for a new key over the node's hub
  link, once two thirds of the current one's validity have passed; it keeps the node UUID and the
  roles.
- **Management port** — The one abstract interface through which anything outside a node uses
  it.
  _Avoid:_ node API.
- **Compat RPC** — The adapter that offers the PHP node's JSON-RPC methods on the local socket,
  for Icinga Web 2 and the PHP nodes.
  _Avoid:_ legacy API.
- **Admin socket** — The Unix socket of a running hub over which the hub's own commands reach it,
  such as the backup or the management of tenants and tokens. Only root and the hub's service
  account may open it. Not the local socket.
- **Compatibility contract** — The recorded requests and responses of the PHP node that the
  compat RPC must reproduce.
- **Coverage table** — The test data that maps today's Icinga Web 2 module onto the REST
  interface: one row per table of the central schema, with whether the module reads or writes it
  and what serves each access, and single rows for the special operations, the methods of the
  module's JSON API, its Grafana endpoints, and its calls of the compat RPC. Each row names a
  resource type, a special operation, why the module never reaches the table, the ticket that
  builds it, or a gap the maintainer accepted.
- **Contract case** — One request of the compatibility contract, as Icinga Web 2 sends it, with
  the response the PHP node gave and the places compared by structure instead of exactly.
- **Contract fixture** — The state a node holds for the compatibility contract to run against
  it: a credential, a device that answers and one that does not, discovery responders, and a
  metric store with RRD files.
- **Resource type** — An object type of the REST interface, described once by its fields, its
  reference fields, its tenant binding, the token roles that read and write it, its operations, its
  filters, its validation rules, and its extensions; one generic core derives its operations and
  checks from that description.
- **Tenant binding** — How a resource type ties its objects to a tenant: to their own tenant,
  through a parent object, or shared and read-only for every tenant.
- **Placement** — Where a rack stands in a facility, or a device sits in a rack: the container,
  the height units the object takes there, and its offsets along the container's axes. A rack and
  a device each hold one placement at most, as fields of their own.
- **Reference data** — The tables every tenant reads and none writes: the vendors of blocks of
  MAC addresses, the postal codes, the autonomous systems, and the countries of ranges of IP
  addresses. A resource type of them is shared and read-only.
- **Distribution hook** — The extension of a resource type by which each committed write of it
  passes the point that starts the distribution of configuration to the edge nodes.
- **Special operation** — An operation of the REST interface that does more than storing and that
  no extension of a resource type serves: measurements and the Grafana endpoints of measurements,
  and calls to edge nodes.
- **API token** — The bearer secret a REST client presents, which the hub's command issues bound
  to one tenant and one role, `read` or `admin`, and shows once; the hub keeps its hash alone.
  _Avoid:_ API key.
- **Token file** — The file `api-tokens` in the hub's state directory, apart from the central
  database, that holds the identifier, tenant, role, and hash of each API token.
- **Routing target** — The node or metric store a call on the local socket or a peer link is
  meant for, named by the `target` member of the request; a node passes a call for another on.
  Not a target in the sense above.
- **Routing message** — A call that a node sends over a new peer link to learn which nodes the
  other side is directly connected to, so that it can route calls to them; in the PHP mesh
  `node.getDirectlyConnectedNodes`, described in `schema/php-hub/mesh-protocol.md`.
- **Peer type** — How a PHP node classes the other side of a link: anonymous, peer, or control.
  Known only to the PHP-hub adapter; no call depends on it. Not a certificate role.
- **Own hub** — A hub that a node links to itself, by its configured peers, and whose calls of the
  access class `OwnHubs` it takes; it learns no route to an own hub through another peer.
- **Followed hub** — The one hub, PHP or Rust, whose assignment an edge node applies and whose
  acknowledgements bound what the node keeps of its change stream. In shadow operation a node links
  to two hubs and follows one of them.
- **Mixed operation** — The period in which PHP nodes and Rust nodes run in one mesh.
- **Target** — A device or service that a node queries, with its address and its credential.
  _Avoid:_ SNMP agent.
- **Credential** — The secret data needed to query a target, such as an SNMP community or SNMPv3
  user keys.
- **Credential key** — The key of a hub in SQLite mode that seals the secrets of the credentials
  at rest, a file apart from the database and its backups. Not the sealing key of a hub link.
- **Allowed networks** — The IPv4 and IPv6 prefixes an operator names for a node, outside which it
  sends no credential. Absent, they allow every address; an empty list allows none.
- **Tenant** — The owner of a set of targets, inventory, and measurements, kept apart from other
  tenants.
  _Avoid:_ customer.
- **Default tenant** — The one shared tenant of every node, target, credential, and record that
  names no tenant and is bound to its own tenant. A record bound through a parent takes its
  parent's tenant instead. An RRD file without a target belongs to the default tenant only where
  the hub records it so
  ([API-versioned-rest-management §14](adr/API-versioned-rest-management.md)). The shared
  lifecycles and environments (the defaults and those the hub's administrator creates with the
  hub's command) and the reference data belong to no tenant and are shared with every tenant.
- **Scenario** — A definition of what to collect: a source, a mapping, and a destination.
  _Avoid:_ poll task.
- **Scenario definition** — The data file under `scenarios/` that defines one scenario; the
  build refuses one with an error, naming the scenario.
- **Device profile** — The data file under `profiles/` that describes one device family: the
  targets it matches by sysObjectID and sysDescr, the scenarios that run on them, and their
  quirks; the build refuses one with an error, naming the profile. A target that no other profile
  matches gets the profile `generic`.
  _Avoid:_ device template, OS definition.
- **Variant** — One of several scenarios that read the same thing from different vendor MIBs. A
  variant declares a probe, an object identifier below which a target that answers the variant
  holds an object; a device profile runs the first variant of a list whose probe the target
  answers to a getNext. A list of one runs its scenario where the target answers the probe.
- **Quirk** — A way a device family departs from the defaults of a node, carried by its device
  profile: the rows of a getBulk request, the timeout, the rule by which a community names an
  SNMP context, whether a node asks contexts over communities at all, or the rule by which an
  SNMPv3 user names one.
- **SNMP context** — A part of the objects of a target that a request names besides the default
  one. SNMPv3 names it by the context name, or by a user the device profile's rule writes, as
  FortiOS does for a VDOM. SNMPv1 and SNMPv2c name it by a community the profile's rule writes,
  where the profile asks contexts over communities. A Cisco device serves the tables of a VRF in a
  context of its own; a node asks those over SNMPv3 only.
- **VRF** — A routing table of a device apart from its global one, with its own interfaces and
  BGP peers; Junos configures it as an instance of type vrf, Huawei as a VPN instance.
- **Routing instance** — The part of a BGP peer's key that tells the VRF it belongs to, as text:
  the VRF's name where the source names it, the source's number of the VRF otherwise, and
  `default` for the default VRF in every source.
- **Join** — The part of a scenario's mapping that adds to a row of a table the fields of the row
  of a further table whose field matches, such as the peer of a prefix counter.
- **Source** — The protocol part of a scenario: which request or subscription, against what, how
  often.
- **Mapping** — The part of a scenario that turns raw values into fields, including conversions.
  _Avoid:_ data mangler.
- **Collector** — An adapter that obtains raw values; a poll collector asks on a schedule, a push
  receiver listens.
- **Measurement** — One timestamped numeric value of a metric.
  _Avoid:_ data point.
- **Metric store** — The rrdcached-backed store of measurements on a node.
  _Avoid:_ RRD store.
- **Inventory** — The structured state of targets: systems, hardware entities, interfaces,
  software, neighbours.
- **Inventory record** — One item of the inventory of a target: a record type, a key, and
  fields, named in the words of the domain. Whoever stores it computes its checksum.
  _Avoid:_ table entry.
- **Record type** — The kind of an inventory record, such as `interface_config` or
  `physical_entity`; a scenario's inventory destination names it.
- **Translation** — The data of the PHP-hub adapter that maps record types, fields, and keys to
  the tables, columns, and key properties of the central schema.
- **State store** — The embedded store on a node that holds inventory records and the change
  stream.
  _Avoid:_ Redis tables.
- **Change stream** — The ordered log of inventory changes of one node.
  _Avoid:_ DB stream.
- **Change stream entry** — One change of one inventory record in a change stream: its action
  (create, update, or delete), the record's type, its key, and its fields.
- **Stream position** — The place in a change stream up to which a reader has processed changes.
  On the local socket and the peer link it has the form of a Redis stream ID, `<ms>-<n>`, and
  a request may also name `+` (the last entry), `-` (the first), or `0-0` (before the first).
- **Trap** — An SNMP trap or inform a target sent to an edge node, as the node keeps it: when it
  arrived, from which address, in which version, the trap OID, and the variable bindings.
- **Trap stream** — The ordered log of the SNMP traps and informs an edge node received, which it
  offers over the hub link only to its followed hub. It keeps its own bounds per target and in age.
- **Central schema** — The MySQL schema of the PHP hub's central inventory, from
  `inventory-feature`, described in `schema/php-hub/central-schema.md`. Its tables, columns, key
  properties, and checksums are known only to the PHP-hub adapter.
- **Central database** — The SQLite database of a hub, `inventory.db` in its state directory,
  which holds the central inventory in a schema of this project, not the central schema. Only the
  running hub opens it, and a lock file beside it keeps a second hub out.
- **SQLite mode** — A hub that keeps the central inventory in its central database. The default.
- **MySQL mode** — A hub, built with the Cargo feature `mysql`, that runs on the PHP hub's MySQL
  or MariaDB database in the central schema, for today's Icinga Web 2 module.
- **Discovery** — The scan of address ranges for targets that answer.
  _Avoid:_ scan job.
- **Discovery job** — One running or finished discovery with its results.
- **Recorded walk** — A file of SNMP responses captured from a real device, or written from a
  MIB as a synthetic device, in the snmprec format of snmpsim; replayed by a simulator and by the
  golden tests.
  _Avoid:_ snmprec, fixture walk.
- **Golden file** — The expected output on a recorded walk, which the replay through the mapping,
  and for inventory records through the PHP-hub adapter, must equal: the PHP node's output for a
  scenario the PHP node runs, otherwise the Rust node's output as reviewed when the scenario was
  added.
- **Baseline** — The measured performance of the PHP node that Q-1 compares against.
- **Shadow operation** — PHP and Rust nodes querying the same targets into separate stores, for
  comparison. For the hubs: the Rust hub reads the same edge nodes' change streams beside the PHP
  hub into a store of its own, while the edge nodes follow the PHP hub.
- **Configuration drift** — The targets, discovery candidates, and credentials that Icinga Web 2
  writes into the PHP hub's database during shadow operation, after the Rust hub's copy or import
  of it, and that only the PHP hub therefore holds.
- **Known difference** — A difference between the PHP hub and the Rust hub that G-4 names as an
  exception, with its reason.
