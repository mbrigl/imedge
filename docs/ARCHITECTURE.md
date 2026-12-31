# Architecture — IMEdge Node (Rust)

> The system **as it stands today**: the parts it is built from, what each is responsible for, and
> how they fit together. It holds no rule and no decision. It names the ADR behind each structural
> choice; where it disagrees with an accepted ADR, the ADR is right and this document is stale. It
> is updated in the same change as the structure it describes
> ([NUC-documents-are-fixed](adr/NUC-documents-are-fixed.md)).
>
> **Last design revision:** 2026-12-22, due after 150 changes. The number is this project's to set
> ([NUC-design-is-revised §4](adr/NUC-design-is-revised.md)).

## Context

What sits outside the system and what crosses its boundary. A diagram earns its place here more
than anywhere else, and none beats one that has stopped being true.

The code is the Cargo workspace under `crates/`: the edge node of step 1, which polls the SNMP,
TCP, and ICMP targets its PHP hub hands it, keeps their measurements in RRD files and their
inventory records in a state store, joins the PHP mesh as a PHP edge node does, serves Icinga Web 2
through the compat RPC, and takes over a PHP edge node in place (`imedge migrate-php`). The hub of
step 2 is the program `imedge-hub`. It keeps the central inventory, targets, credentials, and
tenants in SQLite, or, built with the MySQL mode, in the PHP hub's database. It registers its Rust
edge nodes over the hub link, writes their change streams and traps, and hands each its
assignment. It serves REST under `/api/v1` in SQLite mode, and the compat RPC on the local socket
in MySQL mode. In SQLite mode it also stores Icinga performance data in RRD files, exports it to
ClickHouse where configured, and forwards traps to the Icinga API. Its CA issues, enrolls, and
renews node certificates. Its commands copy its database and tokens, manage tenants, tokens, and
node certificates over the admin socket, import a PHP hub's database, compare the PHP hub with the
Rust hub in shadow operation, and switch the hub. The PHP
node that this project replaces, and the interfaces it keeps, are described in
[`reference/README.md`](reference/README.md). The structure follows
[ARC-roles-and-protocol-crates](adr/ARC-roles-and-protocol-crates.md) and
[ARC-roles-and-protocol-crates](adr/ARC-roles-and-protocol-crates.md), with protocol crates beside
the core that this node and the discovery solution share.
The migration plan closed with the design revision of 2026-12-23
(`docs/plan/rust-migration/spec.md` in the history), the hub's with that of 2026-12-07
(`docs/plan/hub/spec.md` in the history). What step 1 left open, walks of real devices, waits in
[`backlog/real-device-walks-wait-for-captures.md`](backlog/real-device-walks-wait-for-captures.md).

Outside the system, once built: monitored devices (SNMP and further protocols), PHP nodes of the
same mesh during the mixed operation, the central MySQL database, rrdcached and rrdtool, Icinga 2
and its API, Icinga Web 2, ClickHouse, and further clients of the REST interface, such as Grafana.

The host crosses the boundary through its adapter alone: what the host reads and the scripts
that call it, on GitHub under `.github/`. The core of the template, the git hooks and the scripts
of the skills with their library, and in a project its own scripts under `scripts/`, needs git
and bash alone ([NUC-host-is-an-adapter](adr/NUC-host-is-an-adapter.md)). Its hooks hand their
work to `nuc` where it is installed
([NUC-hooks-and-index-run-nuc](adr/NUC-hooks-and-index-run-nuc.md)). `nuc` runs the checks and
sensors of the list it carries for the template release the tree names, and
beside them the checks `nuc.toml` declares as `[[check]]` tables
([NUC-checks-run-by-nuc](adr/NUC-checks-run-by-nuc.md)).

## Building blocks

The parts the system is made of, each with one responsibility, named in the vocabulary of
[`GLOSSARY.md`](GLOSSARY.md). One level deep, deeper only where the size of a part earns it. The
golden path and the test pattern an agent copies from are named here.

- **`imedge-domain`** — the models of the node: its identity, its node role, and the scenarios
  with their source, mapping, and destinations, and the schedule that spreads the targets of an
  interval over slots
  ([ARC-scenarios-neutral-in-domain](adr/ARC-scenarios-neutral-in-domain.md)). `Spread` spreads
  those of an SNMP scenario as the PHP scheduler does: 20 slots per interval at times of the wall
  clock shifted by the scenario's offset, each target in the slot of a hash of the scenario's UUID
  and its own; the nine scenarios the PHP scheduler runs carry its UUIDs, and
  `tests/scheduler.rs` holds the slots to those `bench/scheduler_golden.php` took from the PHP
  classes. `stream.rs` holds the change stream's words: the `StreamPosition` the stream orders
  its entries by, written in the form of a Redis stream ID, a `Change` with the record before and
  after it, and the `RecordUpdate` of one
  poll with the record types it yielded in full and the records it removes by type and key
  ([DAT-embedded-store-replaces-redis](adr/DAT-embedded-store-replaces-redis.md)).
  `trap.rs` holds the trap a target sent: its arrival, source address, version, kind (trap or
  inform), trap OID, uptime, and variable bindings as text. An SNMPv1 trap takes the trap OID of
  SNMPv2, as section 3.1 of RFC 3584 derives it. `Trap::bounded` cuts a value to 1 KiB and a trap to
  4 KiB of text and marks it cut. `KeptTrap` adds the trap's position in the trap stream and its
  target. The bounds of the trap stream are 1,000 traps per target by default, 72 hours, and 500,000
  traps of all targets together.
  `metric_file.rs` describes an RRD file of a metric store, `MetricFile`, and yields its records:
  the archive set and each archive, the data source list and each data source, keyed by their
  definitions in rrdtool's syntax so that files of one layout share them, and the file itself,
  in that order. `discovery.rs` reads a seed of discovery in the style of NeDi's seed files one
  address at a time: it keeps the text once and reads a line when it is asked for, and holds a
  range as its next and last number, so neither its lines nor its ranges take memory of their
  number. A seed over `SEED_AT_MOST` (1 MiB), a line over `LINE_AT_MOST` (128) bytes or with
  more ranges than its address has places (4, or 8 in an IPv6 line), a number of a range of more
  digits than a place takes (3, or 4 in an IPv6 line), and an IPv4 range past 255 are refused
  where they come, so one address costs about a microsecond at most. `networks.rs`
  holds `AllowedNetworks`, the networks a node may send a stored credential to: every address,
  or the IPv4 and IPv6 prefixes the operator names, at most `NETWORKS_AT_MOST` (1,024), an
  IPv4-mapped IPv6 address and one of NAT64's `64:ff9b::/96` judged as IPv4. It performs no
  I/O
  and depends on pure utility crates only
  ([ARC-roles-and-protocol-crates](adr/ARC-roles-and-protocol-crates.md)).
  - Its build script reads every definition under `scenarios/` with `scenario/definition.rs`,
    fails the build on an error, naming the scenario, and embeds the files. It and the crate
    include `oid.rs`, the one reader of a dotted object identifier, which the SNMP port and
    recorded walks call too. `Scenario::defined` reads one, `Scenario::configured` gives a TCP
    or ICMP definition the operator's targets and interval.
  - The mapping turns raw values, named by object identifier for SNMP, into the rows of a get or
    of a table, split by the instance identifier, with the conversions and label maps of the
    definition. A row goes to metrics as measured instances and to inventory records
    (`record.rs`): a record type, a key, and fields, all named in the words of the domain
    ([ARC-php-schema-in-shared-crate](adr/ARC-php-schema-in-shared-crate.md)). An index part decodes
    an integer, with labels where the definition names them, an IPv4 address, a string, or an
    InetAddress with or without its length octet; a join adds to a row the fields of the row of a
    further table whose field matches. A table may be asked in every SNMP context of a target: the
    raw values of each further context follow its name and VRF, which a field reads as
    `snmp_context` and `vrf`, both empty for the default context; a text field may name what an
    empty value stands for, so the scenarios write the default VRF as `default`.
    `SnmpContext::named_by` (`context.rs`) reads a target's contexts from its `snmp_context`
    records.
  - `recorded_walk.rs` reads a recorded walk in the snmprec format of snmpsim and answers a
    scenario's request from it; the golden tests replay the walks under `tests/golden/walks/`
    with it, through the scenarios of the device profile `generic`.
  - `profile.rs` holds the device profiles under `profiles/`, which the build script checks
    with `profile/definition.rs` against the scenario definitions and embeds. `Profiles::classify`
    gives a target the profile whose sysObjectID prefix is longest, then whose sysDescr pattern
    matched, then of the highest priority, or `generic`; `Profile::select` gives the scenarios
    that run on it, of each list of vendor variants the first whose probe the target answered.
    A profile carries `Quirks`: the rows of a getBulk request, the timeout, and the
    `ContextRule` by which an SNMPv1 or SNMPv2c community names an SNMP context.
    `tests/profiles.rs` replays a synthetic walk per profile under `tests/profiles/`, walks
    written from a MIB under `tests/profiles/mibs/` for tables no public walk holds, and
    excerpts of Datadog's BSD-licensed walks under `tests/profiles/datadog/` with their licence.
- **`scenarios/`** — the scenario definitions as TOML files, one per scenario: the TCP and ICMP
  scenarios and 65 SNMP scenarios, written from the public MIB each names or from Datadog's
  BSD-licensed profiles where it says so, and, where `scenarios/NOTICE.md` says so, held to or
  derived from the PHP node's scenario classes, as the three of Icom, whose MIB is not public. The
  scenarios of BGP and VRF map the MIB of each vendor into the record types `bgp_peer`,
  `bgp_peer_address_family`, `vrf`, and `vrf_interface`, keyed by the routing instance as text,
  `default` for the default VRF, and with the AFI and SAFI as names; `cisco-context-mapping`,
  `junos-routing-instances` (a VRF's routing instance), and `fortigate-vdoms` (a VDOM) yield
  `snmp_context` records; `tests/routing.rs` of the domain replays them on a synthetic walk per MIB
  under `tests/routing/`. The scenarios of LLDP-MIB, OSPF-MIB, BFD-STD-MIB, UCD-SNMP-MIB, and
  Cisco's memory pools yield the record types `lldp_neighbour`, `ospf_neighbour`, `ospf_interface`,
  `bfd_session`, and `memory_pool`, which the PHP-hub adapter withholds, and measurements; the OSPF
  scenarios ask each SNMP context and key by the routing instance, like `bgp-peers`, and their
  records and those of BFD name states by the words of the MIB, their measurements by its numbers.
  `cisco-bfd-sessions` and `juniper-bfd-sessions` read `bfd_session` from the vendors' own copies of
  the BFD MIB draft on routers without BFD-STD-MIB, and `juniper-operating` reads the components of
  a Junos chassis from jnxOperatingTable of JUNIPER-MIB as `chassis_component` records and
  measurements, where ENTITY-MIB is missing. A file names the source, the fields with their raw
  value and conversion, the index of a table, and the metrics, records, and events it feeds; a
  vendor variant names its probe.
- **`profiles/`** — the device profiles as TOML files, one per device family: `generic`, which
  runs the scenarios the PHP node runs on every target, and the families of Cisco IOS, IOS-XE,
  and NX-OS, Juniper Junos, Arista EOS, Huawei VRP, HPE Aruba AOS-CX, Fortinet FortiOS, LANCOM
  LCOS, MikroTik RouterOS, UPS-MIB devices, APC UPS, Eaton ePDU, Dell iDRAC, HPE iLO, and Linux
  with Net-SNMP. A router's profile runs the BGP scenario of its vendor's MIB before
  `bgp-peers`, and the scenarios of address families, VRFs, and SNMP contexts where the target
  answers their probes. The switch and router families probe LLDP, the router families OSPF and
  BFD, and the Cisco profiles pick the memory pools of CISCO-ENHANCED-MEMPOOL-MIB or of
  CISCO-MEMORY-POOL-MIB; Linux with Net-SNMP runs the memory, load, and processor counters of
  UCD-SNMP-MIB. Each runs at least the scenarios of `generic`, with the 32-bit traffic of
  `interface-traffic-32` as the variant for a device without 64-bit counters. A profile names
  the sources of its rules, and a profile that no walk of a real device confirms names the
  device checks it still needs.
- **`imedge-app`** — the use cases and the port traits: `run_node` with the ports
  `ServiceManager`, told when the node is ready and when it stops, and `StopRequest`, awaited in
  between; `run_scenarios`, the scheduler, and `poll_targets` with the ports `PollCollector`,
  `MetricStore`, and `EventSink`, which also learns of each completed poll, the store, the sink,
  and the inventory travelling as one borrowed `Collection`; the measurement path
  of
  [DAT-metrics-local-sensor-value-travels](adr/DAT-metrics-local-sensor-value-travels.md):
  `MetricQueue`, the bounded channel that implements `MetricStore`, drops and counts on overload,
  never blocks a collector, and keeps the values of one measured instance at one time in one batch,
  and
  `write_measurements`, which takes batches from it to the port `MetricWriter`, the feature
  `testing` bringing `MetricQueue::measurements`, which copies what the queue holds, for tests
  only; the management
  port of the metric stores, `MetricStoreManagement` (`management.rs`), in the words of
  rrdcached and rrdtool, with the typed reads `series`, the values a file holds for a period, and
  `image`, the PNG image rrdtool renders of it, which the hub's calls name; the management port
  of the change stream, `ChangeStream`, which reads it forwards and backwards; the port
  `StateStore` and the use case `Inventory` (`inventory.rs`), which hands the records of each
  poll to the state store, records a target as reachable or
  failing by its health scenario, and lets the other scenarios poll a target with a health
  scenario only while it is reachable, as the PHP poller does, and which has the state store
  delete a target's unconfirmed records once every scenario of the target's plan got its whole
  answer (`expect_polls`, `answered`, and the collectors' `poll_answered`), typed as `Answer`
  (`answer.rs`): whole, partial, or none, the answers of a target's parts joined by one rule,
  whole only where every part is; only a whole answer deletes the records of a table that a poll
  did not yield, and a partial one creates and updates what it yields; the use case
  `MetricFileRecords`
  (`metric_files.rs`), which hands the state store the records of the files a metric store
  created and removes the record of a file it deleted, the store standing where a scenario stands
  and the target named as `Inventory` names it; the definitions of archives and data sources, which
  files share, belong to the node (`metric_file::DEFINITIONS`, which `ChangeStream` admits like a
  known target) and are written once, before the files that name them; the
  management port of the node itself (`node.rs`): `NodeInfo`, what
  the node is as it started, and `NodeManagement`, which answers its connections, the peer links
  and the metric stores, and calls other nodes through the port `PeerLinks`, which passes
  parameters and results on as JSON text unread; the port `SnmpPort` (`ports.rs`, its words in
  `snmp.rs`): a blocking
  batch of get, getNext, getBulk, or walk for many targets, and stop, with
  no set ([SEC-collectors-only-read](adr/SEC-collectors-only-read.md)); and
  `SnmpPollCollector`, the poll collector of the SNMP scenarios over that port, which walks a
  table with one getBulk per round for all its columns, with the rows per request and the timeout
  of each target's profile (`with_quirks`), and asks a request in contexts of each further SNMP
  context of a target as well (`with_contexts`): over SNMPv3 by the context name, or by the user
  the profile's rule `context_user` writes in the default context, as for a FortiGate's VDOMs;
  over SNMPv1 and SNMPv2c only where the profile sets `context_over_community`, by the community
  its rule `context` writes; `plan_targets`
  (`plan.rs`), which asks each target for its sysObjectID and sysDescr and the probes of its
  profile and selects its scenarios, `plan_targets_pinned` keeping the variants pinned to it, and
  `planned_scenarios`, which gives each selected scenario its targets. `performance.rs` is the
  Icinga ingest of the hub: `PerformanceIngest`, the `PerformanceSink` of the receivers, drops a
  check result of more than 256 values, writes the rest through the port `PerformanceStore` into
  the hub's own metric store, and records each file's tenant at the receivers' first write to it
  through the port `PerformanceFiles` (see *Tenant of a file of Icinga performance data* below);
  it hands the store the files of its records the receivers have not written yet, such as those
  an import of the PHP hub records, so their next values go into them. The store reports the
  values it took of each batch; a value it refused, such as one not newer than the last of its
  file or one of a new instance once it holds its bound of files, is not among them. With an
  export set (`with_export`), the ingest hands those values alone to `export.rs` once the store
  wrote them, and nothing of a batch whose write failed: `Export` queues
  its measurements in memory and returns, seals batches of `rows_per_batch` measurements or 4 MiB,
  or what waited five seconds, each with a deduplication token of its own, and holds at most
  `queue_batches` batches and 64 MiB besides the one being sent; a batch past a bound drops the
  oldest, which it counts and logs. Its loop sends the oldest batch through the port
  `MeasurementExport`, sends it again with the same token while ClickHouse is unreachable or
  answers 5xx, after a pause of one to 60 seconds that doubles, logging the outage once, and drops
  and logs a batch ClickHouse refuses with 4xx. A measurement of more than 4 KiB of texts or of no
  finite value is counted and not exported. The export follows
  [DAT-icinga-measurements-optionally-to-clickhouse](adr/DAT-icinga-measurements-optionally-to-clickhouse.md).
  `identities.rs` holds the UUIDs of the targets, which the inventory, the RRD file records, and
  the change stream share as they change while the node runs; a target without one is named by a
  UUID derived from its address, whose records reach no hub. `targets.rs` holds `KnownTargets`,
  the targets and credentials a node is handed, the credentials in memory alone (Q-4); a target
  handed its own UUID loses the records of its derived one (`StateStore::forget_target`). It also
  holds the allowed networks (`KnownTargets::allowing`): a target outside them is held but left out
  of `with_credentials`, which every poll and every plan reads, and `untold_outside` names each such
  target once for the log. `Plans` plans each
  target once, again after a minute where it did not answer, pins its variants in the state store
  (`pin_variants`), polls the health scenario on every target, and reads its SNMP contexts from its
  `snmp_context` records; `ScenarioChoice::PhpNode` plans every target on `generic` alone.
  The change streams over the hub link
  ([API-hub-link-protocol §8](adr/API-hub-link-protocol.md)) have three
  modules. `hub_link.rs` registers a node by its hello. `hub_stream.rs` is the edge node's side:
  `read_changes` answers a hub's read, which records the hub's acknowledgement in the state store,
  or says that the stream keeps the entries above its horizon alone; `Retention` trims what the
  followed hub and the PHP hub's floor no longer need once it is 72 hours old, and only while a hub
  the node does not follow reads the stream. `ingest.rs` is the hub's side, the same for every
  store: `Ingest`, the one writer, takes what the links received into batches through
  `InventoryRepository::write_streams`. It drops an entry at or below the node's position, stops a
  node's stream at an entry whose record does not match its checksum (`InventoryRecord::checksum` of
  the domain), and answers each link with the node's position once the batch is durable; a link
  looks every 12 seconds (`STOPPED_LOOK_EVERY`) whether an operator cleared a stopped stream's
  error. `resources.rs` is the management port of the hub's resources, which the REST interface
  calls alone ([API-versioned-rest-management §1](adr/API-versioned-rest-management.md)): the port
  `ResourceRepository`, the objects of the central inventory by kind as fields of values, each with
  its owner (a tenant, the default tenant, shared, or no one), with `write`, which runs a write's
  checks and its write in one transaction of the store's writer; the port `TokenAuthority`, which
  answers for a presented token its tenant and role; and the port `DistributionPoint`, which
  receives each committed write of a type that the configuration source reads
  (`CONFIGURATION_READS`). `calls.rs` holds the calls of the hub to its edge nodes in the words of
  the domain ([API-hub-link-protocol §10, §11](adr/API-hub-link-protocol.md),
  [API-hub-calls-edge-nodes](adr/API-hub-calls-edge-nodes.md)): `Origin`, the hub itself, the local
  socket, or a token with its tenant and identifier; `Call`, an operation of the node's management
  port: series and graphs of a metric store, the state and the summaries of a file, its flush,
  forget, and delete, the discovery jobs and the drop of one, a walk of a target, the run and the
  poll of a scenario on it, and the list of the node's SNMP scenarios (`scenarios`); `Answer` and
  `CallError`; the node's `HealthReport` and the hub's `NodeHealth`. The port `NodeCalls` is the
  hub's way to its nodes, which the adapter of the hub link implements; `WithHealth` lays the health
  of each node over the objects of `ResourceRepository` as fields of the node. `Answering` is the
  node's side: it holds a token's call to the node's tenant at the calling hub, which that hub's
  assignment names, refuses a call that changes the node from a hub it does not follow, refuses a
  read past the bounds of its answer (`Call::bounded`, with `SeriesRequest::bounded` and
  `GraphRequest::bounded` of `management.rs`: no name twice, at most `SERIES_VALUES_AT_MOST` values
  of a series, `GRAPH_DATA_SOURCES_AT_MOST` data sources of a graph or of summaries, `WALK_AT_MOST`
  bindings of a walk, `TRIGGER_DELAY_AT_MOST` seconds before a poll), and runs the call on the
  metric stores, on `Discovery`, and, where `with_snmp` hands it the node's `SnmpManagement`, on the
  targets the node polls, each named by its UUID and asked with its own credential. A page of a walk
  ends before its bindings take `BINDINGS_BYTES_AT_MOST` by `binding_bytes` and says the walk goes
  on; the run of a scenario answers at most `SCENARIO_AT_MOST` bindings and `BINDINGS_BYTES_AT_MOST`
  of them, or is refused; a node holds at most `TRIGGERED_AT_MOST` polls before they run. A walk and
  the run of a scenario change nothing, so a hub the node does not follow may ask them too. A
  binding travels as the parts of `value_parts`. `distribution.rs` is the distribution of
  configuration to the edge nodes
  ([API-hub-link-protocol §9](adr/API-hub-link-protocol.md)): the port
  `ConfigurationSource`, which reads for one node its tenant, its targets with what their lifecycles
  enable and their health, its discovery candidates, and the credentials they name with their
  secrets; `select`, which keeps the targets whose lifecycle enables monitoring or discovery,
  ordered by address, and the credentials they and the candidates use, and withholds, with the
  reason, a target or a candidate whose tenant or whose credential's tenant is not the node's;
  `Distribution`, the hub's `DistributionPoint`, which logs each change by kind and identifier and
  tells the links that subscribed, and whose `compare` tells them alike where others write the store
  without telling the hub; and, on the edge node, `apply`, which hands a received assignment to
  `KnownTargets`, the use case of the targets that the PHP-hub adapter feeds as well. `compare.rs`
  is the comparison of the shadow operation that `imedge-hub compare` runs: it holds the PHP hub's
  store against the Rust hub's through the ports `InventoryRepository` and `ConfigurationSource` of
  each side, by the rows of the PHP hub's central schema that the port `CentralSchema` translates
  the records into, and the RRD files of each hub's own metric store of Icinga performance data
  through the port `RrdFiles` of each side, which it has flush the Rust hub's files before it reads
  them and never the PHP hub's. It reads both sides again while a node's positions differ, settles
  each node's rows on the last read at which they agreed, and reports the differences of G-4, the
  rows the import leaves out, a known difference of G-4, and the configuration drift (`Report`,
  with its Markdown). `switch.rs` is the
  switch of the PHP hub to the hub that `imedge-hub switch` runs: the order of its steps, the undo
  of each, and its refusals, with the list of what each failure leaves before its code. It takes the
  services of the host through the port `ServiceControl` (`ServiceAction`: the stop, start,
  enabling, and disabling of the PHP hub, the hub, and the socket unit, the tmpfiles, and the owner
  of the metric store), the PHP hub's table of instances and listeners through `PhpHubWatch`, and
  the hub's files through `SwitchFiles`; its tests run it on fakes of these that fail at each step
  in turn. `snmp_management.rs` is the management port of the SNMP targets: their health, a
  scenario's request run once on a target, a page of a walk of a target's subtree, and a triggered
  scenario. It asks only an address that is one of the node's targets, with that target's own
  credential, so that no caller has a stored credential sent elsewhere, and refuses a walk, a
  scenario, or a triggered scenario of an address outside the allowed networks before any request
  (`SnmpManagementError::NotAllowed`). `snmp_targets.rs` holds `SnmpTargets`, the schedule of the
  targets a node is handed over an `SnmpPort`: it plans them, runs their scenarios on a schedule it
  starts anew only where what it polls changes, keeping each scenario's event state (`EventStates`),
  polls a triggered scenario besides it with the target's quirks and contexts, runs a callback of
  the composition root whenever the targets change, and stops the port as it stops. `discovery.rs`
  holds the discovery jobs over the port `DiscoveryPort`: a sweep of the addresses of a seed at the
  PHP node's pace (`PHP_PACING`), its candidates by address and as a stream of its last 1,000
  positions in the form of Redis stream IDs, in memory. A sweep asks only the addresses of the seed
  inside the allowed networks. Before a job starts, the node looks at up to `LOOKED_AHEAD_AT_MOST`
  (256, a /24) addresses outside them for one inside or for the end of the seed: a seed that ends
  there with none, or has a line that is no address before the first, is refused
  (`DiscoveryError::NotAllowed`, `DiscoveryError::Seed`); one whose allowed part lies further on
  starts. The look runs only where the node has room for the job. Its sweep is handed each address
  outside as one it skips (`SweepAddress` `Ok(None)`), so a stopped sweep ends between any two
  addresses. A seed yields at most `ADDRESSES_PER_JOB_AT_MOST` (2^24, a /8, some 56 minutes at the
  PHP node's pace) addresses, asked and skipped; the next fails the sweep with its reason, so no
  seed keeps a sweep going for ever. These three checks are every path by which the node sends a
  stored credential to an address, so the PHP hub's methods, the compat RPC, and the schedule all
  pass them. A credential hides its secrets from Debug and hands them out only through
  `Secret::expose`; `in_context` names an SNMP context by the profile's rule or the SNMPv3 context
  name. `snmp::raw_values` turns an answer into the raw values a scenario's mapping reads. `peer.rs`
  holds what a peer link knows of its peer
  ([SEC-mtls-node-identity-roles](adr/SEC-mtls-node-identity-roles.md)): the certificate roles, the
  `CertificateNames` of a node certificate, an `IdentityPolicy` that turns those into a
  `PeerIdentity` (`Strict` requires the node UUID as a URI) and says whether it took them by a
  transition mode, the port `VerifiedPeers`, by which a link knows its peer by the identity the TLS
  verifier gave it, and `Grants`, the role each RPC namespace requires, checked before a call. A
  role grants only itself: the admin role does not imply the peer role. `traps.rs` holds the traps
  of an edge node (G-10). `TrapIntake` judges each trap the receiver decoded: it takes a trap only
  from the address of a target, an IPv4-mapped address as its IPv4 form, and only with that target's
  credential. That is the community for SNMPv1 and SNMPv2c, compared in constant time, and for
  SNMPv3 the user, the keys the receiver checked it with, and at least the credential's security
  level. A target may send 100 traps at once and 20 a second after that. The queue to the state
  store holds 2,000 traps; a full queue refuses a trap before its target's burst is spent. Each
  refusal is counted by its reason (`TrapCounts`) and names no secret. `TrapIntake::take` says
  whether it queued the trap, and an inform it did not queue, like one the intake refuses, stays
  unacknowledged. `keep_traps` writes at most 500 traps per transaction with a pause of 50 ms
  between two, so a flood takes the state store's writer at most twenty times a second and the
  change stream waits at most one such transaction. `NodeManagement::recent_traps` is the management
  port's listing of the recent traps of a target, newest first, at most 1,000; a node without
  `[traps]` lists none. The port `TrapStore` keeps, lists, and trims the traps, and offers the trap
  stream: the traps after a position in the stream's order (`traps_after`) and its horizon, the
  highest position the age or the bound of all targets dropped (`trap_horizon`); `read_traps`
  answers a read of the stream with the traps, or with `TrapRead::Gone` where the read lies below
  the horizon. A trap dropped past the bound of its target leaves the horizon as it is: the hub then
  misses that trap, as the retention rule says, and no more. `trap_forwarding.rs` is the hub's
  forwarding of the traps of its edge nodes (ticket 13 of the hub, decision 37 of the maintainer):
  `TrapForwarding::keep` keeps the traps of one answer of a node's trap stream through the port
  `HubTrapStore`, once by node and position, and drops one out of the stream's order; `step` sends
  the event of one trap to the port `TrapEvents` at a time. A trap the receiver took or refused for
  good moves the delivery on; one it could not be asked about is tried again after a pause of one
  second, doubled up to 30 seconds, and no trap after it is sent meanwhile. Once every trap of the
  answer is through, `step` records the answer's last position durably, and only then does the hub
  read the stream on: the hub holds one answer per node and asks for no position above the last trap
  the receiver took. A trap whose target the hub knows with another tenant than the node's, or not
  at all, is neither kept nor sent, and is counted. `skip` moves a node's position to the horizon of
  a node that dropped traps the hub never read. `text` is the event's output, and `identifier` the
  trap's identifier `<node UUID>/<ms>-<seq>`.
- **`imedge-adapter-systemd`** — the first adapter: `ServiceManager` by the notification protocol
  of systemd (`NOTIFY_SOCKET`), `StopRequest` by SIGTERM and SIGINT, `EventSink` by lines to the
  journal. For the hub's switch `SystemdServices` implements `ServiceControl` by `systemctl`,
  `systemd-tmpfiles`, and `chown`, and `OperatorCommands` by the commands the operator names, run
  through `bash -c`, the rest going to systemd's; for the hub's migration of a PHP node
  `EdgeCommand` implements `EdgeProgram` by the edge's program `imedge import-php --beside-hub`.
  `passed_udp_socket` takes the UDP socket systemd passes by socket activation
  (`sd_listen_fds(3)`) by its name, through the crate `listenfd`, only where `LISTEN_PID` names
  the node, close-on-exec, and before any thread starts, since it removes `LISTEN_PID` and
  `LISTEN_FDS` from the environment
  ([OPS-systemd-passes-one-trap-socket](adr/OPS-systemd-passes-one-trap-socket.md)). It clears
  `SO_REUSEADDR`, which systemd sets on every socket it binds, on the socket it takes, and fails
  the take where it cannot, so that no later socket binds the trap port beside it
  ([OPS-async-snmp-from-its-release §6](adr/OPS-async-snmp-from-its-release.md)).
  Every further
  adapter is a
  crate `imedge-adapter-<name>` of its own and depends on `imedge-app`, never on another adapter.
- **`imedge-adapter-tcp`**, **`imedge-adapter-icmp`** — the poll collectors of the edge role:
  TCP connection attempts as the PHP `tcp.check` makes them, and ICMP echo to many targets through
  one socket, unprivileged where `net.ipv4.ping_group_range` allows it, raw with `CAP_NET_RAW`
  otherwise. A collector returns raw values and maps nothing; the pattern a collector copies. The
  TCP adapter builds on the protocol crate `proto-tcp` (below): it turns the scenario's
  `TcpConnect` and the targets into the crate's `Attempts` and addresses, and each `Reach` into
  the raw values `reachable` and `connect_time` and the answer of the poll. The ICMP adapter
  builds on `proto-icmp` (below): it turns the scenario's `IcmpEcho` into the crate's `Echo` and
  the IPv4 targets into addresses, refuses an IPv6 target, and turns each round-trip time into the
  raw values `reachable` and `rtt` and the answer of the poll.
- **Protocol crates** `proto-<name>` — the client or receiving side of one network protocol
  toward monitored devices, with types of their own, which this node and the discovery solution
  share. A protocol crate depends on no crate of this workspace but another protocol crate, on no
  crate of Icinga, and holds no scenario, device profile, recorded walk, or SNMP set request; an
  adapter translates between its types and those of `imedge-app`
  ([ARC-roles-and-protocol-crates](adr/ARC-roles-and-protocol-crates.md),
  [ARC-icinga-stays-at-the-edge](adr/ARC-icinga-stays-at-the-edge.md),
  [ARC-scenarios-neutral-in-domain](adr/ARC-scenarios-neutral-in-domain.md)). Each stands
  under `crates/` as a member of this workspace with `publish = false`
  ([OPS-protocol-crates-here-unpublished](adr/OPS-protocol-crates-here-unpublished.md)), and carries
  `license = "MIT"`, its `LICENSE`, a `README.md`, and a `NOTICE.md` of what it rests on
  ([OPS-protocol-crates-here-unpublished](adr/OPS-protocol-crates-here-unpublished.md)).
  The structural test `crates/imedge-node/tests/architecture.rs` knows a protocol crate
  by its prefix `proto-` and holds these rules. The crates `imedge-wire` and `imedge-link` depend
  on no crate of the core either, but serve the mesh and the hub link, not a monitored device, and
  are none.
  - **`proto-tcp`** — `Checker` checks many addresses up to a limit of parallel work, each by its
    `Attempts`: a timeout per attempt and the delays before the next. It answers per address a
    `Reach`, connected with the time the attempt took or unreachable, and `None` for an address
    left when it stops. It closes each connection without sending a byte. `Checker::each` runs a
    caller's own check under the same limit, which the TCP adapter uses to translate each answer.
    The feature `testing` brings `Checker::running` for the TCP adapter's test of the limit across
    polls.
  - **`proto-icmp`** — `Pinger` holds one ICMP socket, unprivileged or raw as the host allows,
    and its receiver thread. `Pinger::echo` sends one echo request to each IPv4 address at the
    `Echo`'s rate, which holds across all callers, and answers per address the round-trip time of
    its first reply within the timeout, or `None`. Each echo is a round of its own, told apart by
    a nonce of the pinger and the round in the payload, so echoes of several callers run at once.
    Its own unit tests hold the packets and the queue of a round, so a workspace that builds it
    runs them.
  - **`proto-snmp`** — `Client` queries many targets with get, getNext, getBulk, and walk, for
    v1, v2c, and SNMPv3 with every authentication and privacy protocol of G-2, and offers no set.
    It owns a tokio runtime and shares one UDP socket per core across all targets; a client-wide
    limit caps the targets in flight. It keeps three bounded caches: the engine of each address,
    the master keys of each credential, and a client per target and credential that keeps the
    localized keys, which the key extension of Reeder makes costly to derive. It drops a client and
    its engine on a changed engine, a wrong digest, a decryption error, or three timeouts in a
    row, so a replaced device is queried again. A query waits for a target as long as the target's
    timeout says, where it names one. The boots epoch of DES and 3DES privacy lives in
    `<state dir>/snmp-des-boots` of the caller's `Settings`. `Client::query` blocks its caller
    and answers per target with variable bindings or an `Error`; a `Secret` shows itself to no
    formatter (Q-4). It builds on the release of async-snmp from crates.io, and its `README.md`
    states the one dependency entry a workspace that builds it names, with no patch entry; its
    test `des_and_3des_answers_with_a_whole_padding_block_are_read` answers from a stand-in agent
    of its own, built with async-snmp, and fails when async-snmp drops a DES or 3DES answer padded
    with a whole block
    ([OPS-async-snmp-from-its-release](adr/OPS-async-snmp-from-its-release.md)).
    `Sweep::start` sweeps the addresses its caller hands with one SNMPv2c get of the
    objects the caller names, sent with the caller's community at the caller's `Pacing` from a
    UDP socket of its own on two threads, and hands every answer to a request it sent to the
    caller's callback; an address the caller hands as skipped costs no request and receives no
    community, an IPv6 address is skipped, and an address that is an error fails the sweep. Its
    number is the socket's port. While it skips addresses it also pauses once it has spent a tenth
    of its pause since the last (`SKIPPING_PER_PAUSE`), so a skipping sweep keeps at most about
    9 % of a core, whatever one skip costs. `Sweep::progress` and `Sweep::stop` serve its caller.
    The crate names its threads and its lines on standard error in its own words, `proto-snmp`,
    `proto-snmp-trap`, and `snmp-sweep-send` and `snmp-sweep-recv`, without a priority prefix of
    the journal; the structural test fails on `imedge` or `the node` in a string of the `src/` of
    a protocol crate.
    `TrapReceiver::start` receives traps and informs of v1, v2c, and v3 on one UDP socket its
    caller bound or was passed, and keeps that socket for its whole life. It reads each datagram
    itself and hands it to the socketless notification processor of async-snmp, and sends each
    answer from the address the datagram reached, on Linux by `IP_PKTINFO` and `IPV6_RECVPKTINFO`
    through `nix`. It asks the caller's `Judgement` for each trap the processor let through, with
    the source and a `Claim` (the community, or the SNMPv3 user, its level, and the caller's
    credential whose keys checked it), and builds the crate's `Trap`, in the form of SNMPv2 that
    RFC 3584 derives for an SNMPv1 trap, only for the caller to take it; an inform is acknowledged
    only where the caller took it
    ([OPS-async-snmp-from-its-release §7](adr/OPS-async-snmp-from-its-release.md)). When the
    caller's users change, it builds a new processor with the master keys of its key cache, and
    binds no socket for it. The engine ID and boots of SNMPv3 informs live in the file the
    caller names, and the boots rise with every start and every new build; a build that keeps
    failing raises them once. It hands the count of SNMPv3 messages async-snmp refused before the
    judgement to `Judgement::refused`, and no line it reports names a community, a user, or a key
    (Q-4). Its own unit tests hold the client cache, the DES boots epoch, the key cache with the
    vectors of the key extension under `tests/vectors/`, the translation from async-snmp and its
    reading of errors, the pace of a sweep, and the engine of the trap receiver, so a workspace
    that builds it runs them. The feature `testing` brings only the counts of clients kept and
    built.
- **`imedge-adapter-snmp`** — `SnmpPort`, `DiscoveryPort`, and the trap receiver on the protocol
  crate `proto-snmp` (above), which builds on async-snmp with its RustCrypto backend, for v1,
  v2c, and SNMPv3 with every authentication and privacy protocol of G-2
  ([OPS-one-crate-per-port](adr/OPS-one-crate-per-port.md)). The workspace builds
  async-snmp 0.20.2 from its release on crates.io, with no copy and no patch entry: the release
  accepts a whole block of DES and 3DES padding by its default decoding, and binds its client
  sockets without `SO_REUSEADDR`, so that no other socket shares their ports and receives their
  answers ([OPS-async-snmp-from-its-release](adr/OPS-async-snmp-from-its-release.md)).
  Neither the adapter nor `proto-snmp` sets `SO_REUSEADDR` or `SO_REUSEPORT` on a UDP socket it
  binds or takes. `SnmpCollector` translates the port's operation, targets, and credentials into
  the words of `proto-snmp` and its answers back, one to one (`translate.rs`); `Settings` is the
  crate's. The application crate applies the context and user rules of a device profile before a
  credential reaches the port. The hooks for tests `cached_clients` and `built_clients` forward to
  the crate's. Its tests run against snmpsim, which
  needs the Python package `cryptography` for privacy, and against the agent of async-snmp in
  process; `tests/routing.rs` has that agent serve the routing walks per community and reads BGP
  peers and the VRFs of SNMP contexts through the adapter and `SnmpPollCollector`.
  `discovery.rs` implements `DiscoveryPort` on the crate's `Sweep`: it passes the objects of
  discovery of the domain, the community, the pacing, which sends in bursts with pauses as the
  PHP node's `ScanJob` does, and the addresses of the application crate, those outside the
  allowed networks handed as skipped; it translates each answer and the progress back.
  `traps.rs` is the receiver of traps and informs of v1, v2c, and v3 on the crate's
  `TrapReceiver`, so the project needs no receiver of its own. It only listens and answers an
  inform it took ([SEC-collectors-only-read](adr/SEC-collectors-only-read.md)). It implements the
  crate's `Judgement` with `TrapIntake`: it hands the intake's SNMPv3 users to the crate with their
  security in the crate's words, translates each `Claim` into the intake's, and builds the
  domain's `Trap` from the crate's, with each binding as text, only once the intake judged it, so
  an inform is acknowledged only once the intake queued its trap. The receiver keeps one UDP
  socket for its whole life, the one systemd passed or one the adapter bound itself
  (`TrapReceiver::start_on`, `TrapReceiver::start`), an IPv6 address for IPv4 too, whatever
  `net.ipv6.bindv6only` says. async-snmp checks an SNMPv3 message with the keys of its user, which
  it holds by user name, so the crate builds a new notification processor when the SNMPv3 users
  of the targets change. It never binds again, and a datagram sent meanwhile waits in the socket
  ([OPS-systemd-passes-one-trap-socket](adr/OPS-systemd-passes-one-trap-socket.md),
  [OPS-async-snmp-from-its-release §7](adr/OPS-async-snmp-from-its-release.md)). A lasting
  failure of that build is logged once a minute.
  Where two credentials share a user name with other keys, the credential of the lowest UUID is
  checked and the others' traps are refused, which the log names by credential UUID. The node is the
  authoritative engine of an SNMPv3 inform. Its engine ID and boots live in `<state
  dir>/snmp-trap-engine`, which the adapter names to the crate. The SNMPv3 messages async-snmp
  refuses before the judgement count as traps without the target's credential. No log line names a
  community, a user, or a key (Q-4). `tests/traps.rs` sends traps and informs with `snmptrap` of
  net-snmp.
- **`imedge-adapter-rrd`** — the metric store on rrdcached and rrdtool
  ([OPS-one-crate-per-port §5](adr/OPS-one-crate-per-port.md)): `MetricWriter` and
  `MetricStoreManagement` for the metric stores of the configuration. Each store starts its own
  rrdcached with the directories and options of the PHP metric store (`daemon.rs`), so it takes
  over a PHP store's files and journal in place. `rrdcached.rs` is the client of the rrdcached
  protocol, written here. Where the store started its rrdcached, each connection, the wait of
  `Daemon::start` among them, reads the peer of the socket (`SO_PEERCRED`, nix's `getsockopt`) and
  sends nothing where another process listens there, and a store that stopped its rrdcached connects
  nowhere (SEC-helper-sockets-guarded); `store.rs` groups a batch into one update per measured
  instance and second, creates the file of a new instance with `CREATE -O` in the layout of
  `layout.rs` (the PHP node's file names, data source names and types, step, start, and fifteen
  RRAs), and sends the updates as one `BATCH`, counting what rrdcached refuses. `inventory.rs` keeps
  which file holds which instance in `<store>/imedge-rrd-inventory.jsonl`, so a restarted node
  writes into its files; a file whose inventory line was lost is found again by its name, a UUID
  derived from the instance. `rrdtool.rs` runs rrdtool once per command for graphs, exports, and
  summaries, with the command's words, split as rrdtool's pipe mode splits a line, as its arguments,
  in the data directory with the configured locale and time zone, and only the verbs a call allows.
  rrdtool gets no address of an rrdcached, not even `RRDCACHED_ADDRESS` of the node's environment:
  the store flushes each file the command's `DEF`s read (`files_read`) over its own checked
  connection first (`run_flushed`), and refuses a `DEF` in a form whose file it cannot tell as
  rrdtool does, or whose file holds a `\`, which rrdcached reads as an escape
  (SEC-helper-sockets-guarded).
  `files.rs` holds `RrdFileReader`, the port `RrdFiles` of the hub's comparison of the shadow
  operation: it runs `rrdtool last` and `rrdtool fetch` on a file in the C locale, and
  `rrdtool flushcached` through the rrdcached of its socket, where it is given one; the reader of
  the PHP hub's files has none, so that it never has the PHP hub's rrdcached write them. rrdtool
  checks no peer there, so `imedge-hub compare` refuses to run as root, by the effective uid that
  the hub's `main.rs` reads.
  `confined` refuses a `graph` or `graphv` whose file is not `-` and any word that names a daemon,
  so a command writes no file and reaches no rrdcached; it judges the words
  rrdtool runs. Once the composition
  root gives it `MetricFileRecords`, a store reports each file it creates with the facts
  rrdcached's `INFO` gives of it (`info.rs`), deletes the record of a file before its inventory
  line, and `report_unreported` reports the files of the inventory that have no record yet; a
  deletion waits for a report in progress. A new file's UUID derives from the store's UUID and the
  instance, so two nodes measuring one address name their files apart. On the hub, a store is
  also the `PerformanceStore` of the Icinga ingest: it writes the values of a check result by
  their labels, creates a new instance's file only while it holds fewer files than the bound it
  is given, describes a file by its UUID, and takes a file of a record whose instance and name it
  holds neither, a name of its layout alone; such a store reports to no change stream.
  Its tests run against rrdcached and rrdtool, which CI installs, and fail in CI without them;
  `tests/php_parity.rs` compares its files with those the PHP node wrote from the same
  measurements, recorded by `bench/rrd_golden.py`.
- **`imedge-adapter-clickhouse`** — the export of the hub's measurements to ClickHouse
  ([DAT-icinga-measurements-optionally-to-clickhouse](adr/DAT-icinga-measurements-optionally-to-clickhouse.md)),
  which the hub alone wires. `ClickHouse` is the port `MeasurementExport`: it posts each batch as
  one `INSERT INTO <database>.<table> FORMAT JSONEachRow` with its `insert_deduplication_token`
  to the HTTP interface, one line of JSON per measurement in the columns of the table below,
  through `reqwest` on rustls with `ring`, on a runtime of its own. It speaks HTTPS, trusting the
  configured CA or the system's trust store (`rustls-native-certs`), and plain HTTP only to an
  address of the loopback; a URL with a user, a password, a query, or a fragment is refused. The
  user and the password travel in `X-ClickHouse-User` and `X-ClickHouse-Key` alone, and every
  message replaces them where an answer repeats them. It reads 1 KiB of an answer at most and
  waits 10 seconds for a connection and 60 for an answer. Its tests run it against a test double
  of the HTTP interface, plain and over TLS.
- **`imedge-adapter-icinga`** — the Icinga ingest of the hub
  ([ARC-roles-and-protocol-crates §7](adr/ARC-roles-and-protocol-crates.md)), which the hub alone
  wires. `perfdata.rs` reads a line of the performance data spool and the performance data of a
  check as the PHP metrics feature reads them, quirks included
  ([`schema/php-hub/metrics-feature.md`](../schema/php-hub/metrics-feature.md)). `spool.rs` is the
  receiver of the spool: it takes the files `<name>.<digits>` in the order of their names, at most
  10,000 a scan, reads each line of up to 256 KiB, logs a failed line with the file's name and
  number, the first 10 of a file one by one and the number of the rest, hands the values to the
  sink in batches of 1,000 lines and at most 16 MiB of values, and deletes the file once the
  sink took them; a file it cannot open as a regular file without following a link, or of whose
  lines none is performance data, it moves into `failed` of the spool, opened without following
  a link, and logs, and past 1,000 files there, or where `failed` is a link or no directory, it
  deletes it; where it cannot open `failed` otherwise, or the sink fails, the file stays, and
  the receiver reads no later file until that is fixed, so the spool grows but loses no data. The
  performance data of a check result fails whole past 4,096 labels or 4 MiB of values, so that
  reading a line takes time in proportion to its length and bounded memory.
  `api.rs` holds the client of the Icinga API, HTTPS alone with `reqwest` on rustls with `ring`,
  trusting the configured CA alone, with the API user's basic authentication
  ([OPS-one-crate-per-port §6](adr/OPS-one-crate-per-port.md)), and the receiver of the
  event stream `POST /v1/events` of the type `CheckResult` in a queue of the hub's: it reads each
  event of up to 1 MiB, skips a longer one, reads the host, the service, the end of the check,
  and its performance data as the spool receiver does, opens the stream again after a pause of
  one to 30 seconds, also after five minutes of silence, and writes no event of a check at a time
  it wrote already, keeping the last time of 100,000 checks and 8 MiB of their names at most,
  none of a check whose host and service are longer than 1 KiB together. Its tests run the receivers
  against spool files, a TLS test double of the API, and the hub's store on rrdcached; and
  `tests/php_parity.rs` compares the files of the golden spool with those of the PHP metrics
  feature, recorded by `bench/icinga_golden.py`. `tests/icinga2.rs` runs both receivers against
  the program `icinga2`; it is ignored everywhere, CI included, and runs only when asked for with
  `--ignored`, failing where `icinga2` is not installed.
  `traps.rs` sends each trap of the hub's edge nodes to the Icinga API as the result of the
  passive service `SNMP Traps` of the host whose name is the target's UUID, through
  `POST /v1/actions/process-check-result`, implementing the port `TrapEvents` on a runtime and a
  client of its own; [Traps sent to Icinga](#traps-sent-to-icinga) gives the event and what each
  answer makes of the trap. It creates nothing in the configuration of Icinga 2.
- **`imedge-adapter-store`** — the state store in redb
  ([DAT-embedded-store-replaces-redis](adr/DAT-embedded-store-replaces-redis.md)), redb 4.4: the
  records of each target by type, the scenario's UUID, and key, so that two scenarios that write one
  type keep a record each, with the SHA-1 of their encoding, the change stream by position, and the
  version of the format, which it refuses another of. A poll that changes nothing is found by a read
  and writes nothing; otherwise its changes and their entries are written in one transaction,
  durable when `apply` returns. A record of a type the poll yielded in full that it did not yield
  again is deleted, and so is a record the update removes by type and key. A record adopted
  unconfirmed, such as a row of the PHP node it replaced, is marked in a table of its own: a poll
  that yields it confirms it, a complete type deletes none that stays unconfirmed, and
  `delete_unconfirmed` deletes the rest of a target. Positions come from the wall clock, never
  below the last one or the floor a reader set (`start_above`), which lies at most a minute ahead
  of the clock, and the stream keeps about 500,000 entries, as the PHP node's Redis stream, and
  every entry of the definitions of RRD files besides, so that a reader from the start finds each
  before the files that name it. It keeps the position each Rust hub acknowledged in `meta`, and
  `trim_up_to` removes the entries up to a position but the definitions and raises the horizon,
  for the retention of `hub_stream.rs`. The feature `testing` brings `RedbStateStore::keeping`,
  which keeps fewer entries, for tests only. `tests/store.rs` kills a writing process and finds
  every acknowledged change. `traps.rs` implements `TrapStore` in three tables apart from the
  records and the change stream, so that neither hub reads a trap from the change stream: the
  traps by position, the positions of each target, and the count of each target and of all. A
  trap's position comes from the wall clock, never below the last one, which `meta` keeps even
  once its trap is gone. Each write keeps its traps in one transaction and then drops the oldest
  traps of their targets past the bound per target, every trap older than 72 hours, and the
  oldest past 500,000 of all targets (`keeping_traps` of the feature `testing` lowers that). At
  most about 4 KiB of text per trap, that bound is about 2 to 3 GiB of the state store. The age is
  measured on the position, not on `received_ms`, so the trim finds the oldest without a scan.
  Since a position never goes below the last, traps written after the wall clock stepped back
  outlive 72 hours by that step; the bounds per target and of all targets still hold. `trim_traps`
  pauses 50 ms between two of its transactions, so the change stream waits at most one of them,
  and takes none on a store without traps. A store an earlier node wrote gets the tables when it
  opens; its format version stays. The trap stream reads the traps by position after a position
  (`traps_after`), and `meta` keeps its horizon, which the drops by age and by the bound of all
  targets raise to the last position they dropped, both of which drop the oldest first.
- **`imedge-adapter-compat`** — the compat RPC
  ([API-icinga-via-compat-adapter](adr/API-icinga-via-compat-adapter.md)): the local socket,
  mode 0660, framed by `imedge-wire`, a thread per connection. It routes a request by its target
  as the PHP node does: the node answers `node.*` and `metrics.getStores`, a metric store `rrd.*`
  and `metricStore.*`, and a request for another node goes over `PeerLinks`; one that no link
  reaches gets `-32004 I am not <target>`. It calls only the management port, `NodeManagement`
  and `MetricStoreManagement`, and answers with the PHP node's forms (`node.rs`, `metrics.rs`):
  the node's identity, settings, connections, and listeners, its role as the PHP features
  inventory, metrics, and snmp, the description of each method it answers, the graph info of
  `graphv` with its inline image (`graph.rs`), and the messages of rrdcached and rrdtool. Its
  errors carry the PHP node's positive code 32603, a deliberate and temporary deviation from
  JSON-RPC 2.0, since the PHP jsonrpc library rewrites the negative codes while PHP code reads
  the answers. `node.enableFeature` loads nothing and answers -32601; `node.getActiveRoutes` is
  not served, by decision, since no caller needs it, and answers -32601 as a method the node does
  not have (`schema/php-hub/mesh-protocol.md`, *Routing messages*); `node.wait` exists in debug
  builds only, and the release build of `check-build.sh` fails on a binary that names it.
  `client.rs` is a client of the socket for the command
  `imedge rpc`. `node.getDbStream` (`stream.rs`) shows the change stream, the last entries first,
  through the `StreamView` the composition root hands in, in the order of the stream: a
  response's `order` of `imedge-wire` (`Request::answer_ordered`), which the wire writes the
  members of the result by; a parsed message has none. `snmp.rs` answers the namespace `snmp`
  from `SnmpManagement` and `Discovery`, the PHP node's scenarios by their names there; it takes an
  address as `ip:port` or as the object `{ip, port}` and walks, two defects of the PHP node it
  fixes as deviations of the contract. A page of a walk ends before the binding that would take its
  JSON past `BYTES_AT_MOST` of `imedge-wire` (16 MiB), with one binding at least, and the client
  asks on from its last OID with `nextOid`, as after a page of `limit` bindings. The results of a
  discovery job end the same way, by address; with no continuation of that method, the node logs
  once per job that the answer was cut (`Discovery::first_cut`), and the stream of a job, which
  keeps its last 1,000 candidates, stays under the bound. An answer of `snmp.scenario` has no
  continuation either, and a cut one would lose rows of a table without a sign: past the bound, the
  node answers an error that names the bound and the scenario, sends no rows, and logs once per
  call, a deviation of the contract (the maintainer, 2026-12-09). A call refused for the allowed
  networks answers -32006 (`ADDRESS_NOT_ALLOWED` of `imedge-wire`) with its reason, and
  `CompatRpc::answer_over` logs it with its method and the link it came over, the local socket or a
  peer link, never with its parameters. `refusals.rs` bounds the rate of those lines: a key of
  method, link, and reason is told once within `REFUSALS_TOLD_FOR` (60 s); within such a window at
  most `REFUSAL_LINES_PER_LINK_AT_MOST` (10) lines go out for one link, the local socket counted as
  one, and at most `REFUSAL_LINES_AT_MOST` (100) over all links, so a peer that floods takes a tenth
  of the lines and another link's first refusal of the window is told with its link and its reason,
  unless ten other links were told before it (the maintainer's decision on the review of ticket 17
  of revision-2026-11-28). A refusal that another node answered to a call the node forwarded to it
  counts toward the share of that node's link (`link_of`), not of the link the call came over, so a
  node certificate takes one share, whether its holder calls the node or answers its forwarded
  calls. Two limits remain, since a message of the mesh names no peer it came from: a request a
  hub passes on counts toward the hub's link, so one peer behind a hub can take the hub's share;
  and a hub on the route to a target can answer in place of the targets behind it and take the
  share of each. A refusal left out over a cap starts no window of its key. The node
  remembers at most `REFUSALS_REMEMBERED_AT_MOST` (1,024) keys and the links of the open window. The
  operator sees a line `refused <method> over <link>: <reason>`, with `, answered by <node>` after
  the link for a forwarded call, followed, where the node left refusals out, by `(N like it left
  out)` for that key and `(N refusals left out over the caps of 10 lines a link and 100 lines in
  60 s)` for all keys. Each part is cut to `REFUSAL_PART_BYTES_AT_MOST` (256) bytes with its
  control characters, backslashes, separators of lines, and controls of the direction of text
  escaped, since the reason of a call passed on to another node is that node's free text: a peer
  neither fills the memory, at most 937,380 bytes by capacity as measured, nor writes a journal
  line of its own. The PHP node has no such
  networks, so the contract, recorded without them, records no deviation for it. Nor does it for the
  seeds of `snmp.scanRanges` the node refuses though the PHP node takes them, deliberately, since no
  operator writes them and no case holds one: a seed over 1 MiB, a line over 128 bytes, a line with
  more ranges than its address has places (a chain such as `10.0.0.1-1-1-1-1`, which the PHP node
  expands into repeated addresses), a number padded past the digits of a place (`10.0.0.0001-0002`),
  and a seed of more addresses than `ADDRESSES_PER_JOB_AT_MOST` (2^24), whose sweep fails there. Its
  tests run the contract cases of `node.*` and `snmp.*` against it with ports of tests.
  On the hub in MySQL mode, `hub.rs` (`HubRouting`) is the compat RPC's way to the edge nodes
  ([API-mysql-hub-serves-local-socket §4](adr/API-mysql-hub-serves-local-socket.md)): a request
  whose target is a linked edge node, or a metric store that the node's last report of its health
  names, goes to that node as typed calls of `NodeCalls`, with the local socket as their origin
  ([API-hub-link-protocol §10](adr/API-hub-link-protocol.md)), and its answer
  comes back in the PHP node's form; a walk or a scenario names its target by address, which the hub
  finds in the node's assignment. Where no report names a store, the hub asks each linked node that
  has not reported yet for its description (`Describe`), all of them at once, and waits at most
  `DESCRIBED_WITHIN` (3 s), so that a wedged node delays a call by that bound alone. A store that
  two linked nodes hold, as of a cloned machine, is refused with both named and logged, and no call
  goes to either. Where a node that reported holds the store, the hub asks no node that has not
  reported yet, so a clone among those is refused only once it reports. A target that gave no answer
  comes back as the PHP node's timeout, and an address outside the allowed networks with the node's
  code -32006, which `answer_over` logs as a refusal; both by the kind of the failure
  (`CallError::NoAnswer`, `CallError::NotAllowed`), not by its text
  ([API-hub-calls-edge-nodes §1](adr/API-hub-calls-edge-nodes.md)). No JSON-RPC travels over the hub
  link. The calls `inventory.shipConfig*` start the distribution at once and answer `true`, also
  where they name a linked node. `node.getDbStream` of an edge node reads the node's change stream
  backwards over the link (`RemoteChanges`, the call `ChangesBefore`), the changes of the targets
  the hub named alone, and shows them in the PHP hub's tables through the `NodeView` the composition
  hands in; every other read of that stream, `node.streamDbChanges` among them, is not answered
  ([ARC-php-schema-in-shared-crate §9](adr/ARC-php-schema-in-shared-crate.md)). A target the hub
  reaches neither way gets `-32004 I am not <target>`, as from the PHP node. `serve_passed` serves a
  listener that systemd passed and leaves its file in place.
- **`imedge-wire`** — the wire form the peer link and the local socket share: netstring framing
  (`netstring.rs`) and the JSON-RPC 2.0 messages of the PHP nodes with their extra properties,
  `target` among them, and the error codes and error texts both adapters send, each defined
  once (`jsonrpc.rs`), the `StreamId` by which a reader names a stream position in a command,
  `-`, `+`, or `<ms>[-<n>]`, which the compat RPC and `node.streamDbChanges` read; the `$` that
  only the PHP hub asks `node.streamDbChanges` from is the PHP-hub adapter's (`stream_id.rs`);
  the bound in bytes of an answer that holds a list, `BYTES_AT_MOST` (16 MiB), and its count,
  `within` and `json_size`, by which the change stream's answer, a page of a walk, and the
  results of a discovery job end (`answer.rs`); and the framing as a codec of
  tokio-util for a connection the caller holds (`codec.rs`). It computes and performs no I/O.
  The PHP-hub adapter builds its link to the PHP hub on it, and the compat RPC frames the local
  socket with it
  ([ARC-php-schema-in-shared-crate §3](adr/ARC-php-schema-in-shared-crate.md)). It is a crate of its
  own, not an adapter, because two adapters share it and no adapter may depend on another
  ([ARC-roles-and-protocol-crates §5](adr/ARC-roles-and-protocol-crates.md));
  the domain and
  the application crate do not use it.
- **`imedge-php-schema`** — the PHP hub's central schema as data
  ([ARC-php-schema-in-shared-crate §2, §7](adr/ARC-php-schema-in-shared-crate.md)): the
  translation of inventory records into the change stream entries the PHP hub writes, from
  `src/translation.toml`, with its checksums and the records of RRD files in its five tables of
  RRD files under the UUIDv5 of the PHP node's namespace over the definitions of an archive set
  or a data source list (`lib.rs`, `rows.rs`); and the row an entry leaves in its table, with the
  PHP hub's value conversions, a UUID or checksum of 36 characters into 16 bytes, a text of `0x`
  into its bytes, a flag into `y` or `n`, a position into the label of an ENUM, and the record a
  stored row stands for (`stored.rs`). It holds no SQL and performs no I/O. The edge node's
  PHP-hub adapter, the hub's MySQL adapter, the node's migration from the PHP node, and their
  tests use it, and no other crate (`PHP_SCHEMA` of the architecture test). Its golden files under
  `tests/golden/` hold the entries the PHP node writes for the recorded walks and the definitions
  of its RRD files.
- **`imedge-adapter-pki`** — the node's keys and certificates and the mutual TLS of its peer
  links, without the specifics of any CA
  ([SEC-mtls-node-identity-roles](adr/SEC-mtls-node-identity-roles.md)): a new ECDSA P-256 key, a
  certificate signing request that names the node's UUID as common name and as a `urn:uuid:` URI,
  the node's credentials read from PEM, and the crypto provider of rustls, `ring`. `names.rs`
  reads the names of a node certificate: the URI, the common name, and the roles extension, a
  SEQUENCE OF UTF8String at `.509.2` below the base the build variable `IMEDGE_ROLES_OID_BASE`
  sets, the test base `1.3.6.1.4.1.32473` without it (`build.rs`). `tls.rs` holds
  `PeerVerifier`, one verifier for both directions: the chain against the trusted CAs, then the
  names through the identity policy of the trust domain the chain leads to, and on an outgoing
  link the node UUID given as the server name, which `server_name` alone builds; `peer_tls_with`
  builds the client and server configurations from trust domains, TLS 1.3 first and TLS 1.2 with
  safe suites. The verifier keeps the identity it gave each certificate it accepted in `Verified`,
  which implements the port `VerifiedPeers`: rustls hands nothing from a verifier to its
  connection, so a link finds its peer's identity by the certificate the connection holds. An
  entry stays while its certificate is valid, since a resumed session skips the verifier; each new
  entry drops the expired ones, and a verification that would change an entry is refused. The
  feature `testing` brings `TestCa`, a CA of tests that issues certificates of any shape;
  `tests/peer_tls.rs` runs handshakes in memory with it. `tls13_with` builds the same
  configurations with TLS 1.3 alone, for the hub link, and `tls13_server_with` a listener whose
  certificate `Presented` replaces from the next handshake on, as the hub renews its own. `ca.rs`
  holds the hub's CA ([SEC-hub-ca-one-online-key](adr/SEC-hub-ca-one-online-key.md)): one
  self-signed ECDSA P-256 CA of path length 0 that issues, from a node's request whose signature
  it verifies, a node certificate with the node's UUID as URI and DNS name and its roles, under a
  random serial number of 128 bits, valid from five minutes before its issue (`CLOCK_SKEW`), so
  that a peer whose clock lags accepts it at once, and that zeroes its key when dropped.
  `custody.rs` keeps it in the hub's state directory: `keys/ca.key` and `keys/ca.pem` in `keys/` of
  mode 0700, each key of mode 0600 and owned by the hub's user, and the record `ca.fingerprint`. It
  creates the CA only where neither file exists and no fingerprint is recorded, records the
  fingerprint of files without one, and refuses a missing file, a key that does not match, or a
  certificate of another fingerprint, naming the files and the record; a key alone without a record,
  as an interrupted creation leaves it, is refused with the hint to remove it if the creation was
  interrupted, or to put back its certificate if it is the key of a CA in use. It issues the hub's
  own node certificate, `keys/node.pem` with `keys/node.key`, with the roles peer, control, and
  admin, anew with a new key past two thirds of its validity, without a file, or from another CA,
  and keeps the latest certificate it issued per node in `issued/`. It implements the port
  `HubCertificates` of `imedge_app::certificates`, whose `overview` lists each registered node and
  the certificates of the mesh without UUID or roles until the CA issues one for their node.
  `enroll.rs` holds the TLS of the enrollment
  ([SEC-tokens-name-node-until-switch](adr/SEC-tokens-name-node-until-switch.md)):
  `enrollment_server`, TLS 1.3 without a client certificate, presenting the hub's own certificate
  followed by the CA certificate; and `enrollment_client` with `PinnedCa`, which takes as the
  trust anchor the certificate of the hub's chain whose SHA-256 digest is the token's
  fingerprint, verifies the hub's certificate against it, ignores the server name, and requires
  the certificate's URI to carry the hub's node UUID the token names, so that another node's
  certificate of the same CA fails the handshake before the token is sent. `verify_issued`
  checks that a CA issued a certificate, `custody::matches_key` that a certificate holds a key,
  and `ca::requested` reads the node UUID and the key digest of a request whose signature it
  verifies.
- **`imedge-link`** — the protocol of the hub link
  ([API-hub-link-protocol §16](adr/API-hub-link-protocol.md),
  [OPS-one-crate-per-port](adr/OPS-one-crate-per-port.md)): the schema of the package
  `imedge.link.v1` under `proto/`, which `build.rs` compiles with `protox` and hands to
  `prost-build`, so that no build calls `protoc`; the messages of a frame so far, `Hello`,
  `Welcome`, `Refusal`, `Ping`, the hub's read of a change stream `ReadChanges`, and the node's
  answer `Changes` of `ChangeEntry`s or `Gone`, with the bounds `WAIT_AT_MOST` (30 seconds) and
  `ANSWER_AT_MOST` (16 MiB); the hub's `Assignment` of targets and credentials with a generation,
  each secret a `Sealed`, and the node's tenant in `NodeTenant`, and the node's `AssignmentTaken`;
  the hub's `Call` of an operation of the node's management port with its `Origin` and a deadline,
  and the node's `Answer` by the call's id; the hub's `ReadHealth` and the node's `HealthReport`;
  the hub's read of the trap stream `ReadTraps` and the node's answer `Traps` of `TrapEntry`s, or
  `Gone`, or the refusal of a hub the node does not follow; among the operations of a `Call`
  those the compat RPC of the hub's local socket asks, such as `Describe`, `RunRrdtool`,
  `StreamDiscoveryJob`, and `ReadChangesBefore`, a backward read of the change stream that the
  node answers with `PastChanges`, the last changes of at most 1 MiB and one at least; the
  `FailureKind` of an `Answer` that refuses or fails, a target that gave no answer or an address
  outside the allowed networks, which the hub takes by its kind;
  a node takes an assignment, a call, a question for its health, or a read of its trap stream
  only where the `kinds` of its hello name it (`KINDS`); `required_role`, the certificate role
  each message kind requires, the
  control role for an assignment and for a call that changes a metric store or the discovery jobs;
  `seal` and `SealingKey::open`, HPKE of `hpke` with the
  node UUID in the info and the credential UUID, the generation, and the field in the associated
  data; the frame codec of tokio-util with its 4-byte length and its
  bound of 64 MiB; the ALPN protocol `imedge-link/1`; the choice of the highest version both sides
  speak; the default ping after 15 seconds and the end after 45 seconds of silence; and the
  sealing key of a hello, a P-256 key pair of `hpke` held in memory. It performs no I/O.
  `tests/contract.rs` compares the compiled schema with the descriptor set of each released
  version under `contract/v<major>/`, and decodes and encodes its golden frames back unchanged.
  `enroll.rs` holds the enrollment's own package `imedge.enroll.v1`: one `EnrollRequest` of the
  token's id and secret, the certificate signing request, and the node's name, answered by one
  `EnrollResponse`, `Enrolled` with the certificate and the CA certificate or `EnrollRefusal` with
  its reason, under the ALPN protocol `imedge-enroll/1` and frames of at most 64 KiB; and
  `TokenText`, the token as an operator copies it,
  `imedge-enroll-1.<id>.<secret>.<CA fingerprint>.<hub UUID>` in hex. The request's `Debug` and
  the token's hide the secret; `contract/enroll-v1/` holds its descriptor set and golden frames.
  The renewal of a node certificate over the hub link
  ([API-hub-link-protocol](adr/API-hub-link-protocol.md)) is the kind 15,
  `RenewCertificate`, with its answer `CertificateRenewed`, the kind 16 (`RENEWAL_KIND`); the
  node names it in its hello, and the hub in the `kinds` of its welcome, the kinds it takes.
- **`imedge-adapter-hub-link`** — the edge node's side of the hub link: it connects to the
  configured hub, runs TLS 1.3 with the ALPN protocol, refuses a hub whose certificate does not
  carry the configured UUID, sends the hello with a new sealing key, waits for the welcome, and
  holds the link with pings until it falls silent, then links again after `RECONNECT_DELAY`. It
  answers the hub's reads of the change stream of the state store through `read_changes`, one at
  a time: at once where an entry follows, else once one arrives, which it looks for every 200
  ms, or when the wait ends, within the read's bounds, at most 10,000 entries and 16 MiB, and at
  least one entry; a read past its deadline is dropped. It names the assignment in the kinds of its
  hello, and takes an assignment where `HubLinkSettings::assignments` holds the use case of the
  targets, which the composition gives it only while the node follows that hub, and where the
  hub's certificate carries the control role: it opens each secret in memory with the sealing key
  of the hello, applies the assignment through `distribution::apply`, and acknowledges its
  generation, applied or not, with the reason. An assignment names the node's tenant at that hub,
  which it hands to `Answering` where `HubLinkSettings::answering` holds it; the node then names
  the call and the question for the health among its kinds, checks the role each call requires of
  the hub's certificate with `required_role`, hands the call to `Answering`, and answers by the
  call's id, at most 16 calls at once (`CALLS_AT_MOST`), counted until each answer is sent; an
  answer whose call's deadline passed before it is sent is dropped, a call that changes the node
  and waited until its deadline does not run, and an answer over `CALL_ANSWER_AT_MOST` (2 MiB) is
  replaced by the failure that says so. A reader and a writer of the link's frames run side by
  side on bounded queues, so the node reads each frame of the hub as it arrives, also while it
  sends a long answer. The writer sends the answer to a read of the change stream and the
  acknowledgements before the queued answers to calls, and sends the pings; the socket's send
  buffer is held to `SEND_BUFFER` (256 KiB), so that the answers to calls keep the stream's answer
  within its deadline on an uplink of 1 Mbit/s (`UPLINK_AT_LEAST`).
  Where `HubLinkSettings::traps` holds the node's traps, it names the trap stream among its kinds
  and answers the hub's reads of it as it answers those of the change stream, one at a time,
  within the read's bounds and at least one trap, or with `Gone` and the position above which it
  keeps them, where the read lies below the stream's horizon. A hub the node does not follow, as
  `assignments` says, gets the refusal `NOT_FOLLOWED` and none of its traps; the node acknowledges
  nothing, and keeps each trap to its bounds. The composition always gives the node's traps.
  `enroll.rs` sends one enrollment request to the hub's address under `imedge-enroll/1`, within
  15 seconds, and returns the certificate or the hub's refusal. `renew.rs` renews the node's
  certificate over the link where `HubLinkSettings::renewal` holds the composition's `Renewing`
  and the hub's welcome names the renewal: once two thirds of the certificate's validity have
  passed, it asks `Renewing` for a request of a new key, sends it, waits 30 seconds at most for
  the answer, and hands the certificate to `Renewing::keep`, which returns the TLS of the next
  link; the reader then ends the current link once (`LinkError::Renewed`), and `keep_linked`
  takes the new TLS up before it links again. A failed
  renewal is tried again after `RENEWAL_RETRY` (15 minutes) on the same link, or on the next
  link, with a request of the same key, for which a hub that issued already sends the same
  certificate again on either; an answer whose `enroll_again` is set ends the renewal for good,
  and the node logs once that it must enroll again. Where the certificate has expired, the node
  renews nothing and logs once that it must enroll again.
  Where the renewal is due and the welcome does not name it, the node warns once per link that
  its certificate expires unrenewed.
- **`imedge-adapter-node-link`** — the hub's side of the hub link: it accepts links, each on a
  task of its own, at most `HANDSHAKES_AT_MOST` (256) handshakes at once, eight of one address
  or IPv6 /64, and each within `HANDSHAKE_TIMEOUT` (10 seconds), so that a peer that stalls holds
  up no other; it reads the client hello first and chooses by its ALPN protocol: `imedge-link/1`
  continues as the hub link, `imedge-enroll/1`, where the hub serves enrollments
  (`NodeLinkSettings::enrollment`), as an enrollment, and a hello without either is closed before
  the handshake. An enrollment (`enroll.rs`) holds one of 16 slots of its own, two of one
  address or IPv6 /64, not a permit of the handshakes, ends 10 seconds after its accept, reads
  one request and answers once through the use case `Enrollment`, and after 10 refusals within 60
  seconds from one source that source's next requests are refused unread as `LIMITED`. A refused
  token or request counts, and so does a connection that fails its handshake, closes, or stalls
  before its request. Each enrollment is logged with the address, the token's id, the node once
  the token held, and the outcome, never the secret; the connections dropped for the slots and
  those refused unread are logged once a minute at most, with their count. The hub link requires
  a verified identity, reads the hello, and registers the node through
  `hub_link::register` of the application crate before it answers with a welcome or a refusal.
  Where `NodeLinkSettings::renewal` holds the use case `Renewal`, the welcome names the renewal,
  and over a link whose hello names it too the hub takes the node's `RenewCertificate`: it renews
  on a blocking thread with the identity of the link's certificate and the certificate itself,
  one renewal of a link at a time, answers with `CertificateRenewed`, and logs it, or a refusal
  for good with `enroll_again` set. It drops a request whose deadline passed before the CA
  issued. A certificate whose answer the hub sent, issued afresh or again, counts as the link's
  renewal. After it, the link runs `Renewal::renew_again`, which issues nothing: it sends
  the latest certificate again for the replaced one's request of the latest one's key, and
  refuses anything else until the next link, not for good.
  The registration refuses a hello for another node than the certificate, skips a name with `/`,
  refuses a name that is not ASCII of 1 to 255 bytes, as the PHP hub keeps it, keeps a known
  UUID as it is, and refuses a name another node holds, compared without regard to case, naming
  both UUIDs; the port `InventoryRepository::register_node` decides the last two in one
  transaction. Once the link is up, it reads the node's change stream: from the position `Ingest`
  holds for the node, 10,000 entries and 16 MiB at most, with a deadline of 60 seconds; it hands
  each answer to `Ingest` and asks again from the position it returns. An entry it cannot decode,
  or the node's answer `Gone`, stops the node's stream with the error. Where the node's hello names
  the assignment among its kinds, the link sends the node its assignment from `Distribution` after
  the welcome, and again after a change passed the point or a periodic comparison asked, where the
  assignment differs from the one sent last by more than the health of its targets, which the node
  takes only as a seed; each with a new generation and each secret sealed to the key of the hello.
  The links read assignments at most `ASSIGNMENT_READS_AT_ONCE` (2) at once. It logs each object
  withheld with its UUID and reason, why it cannot make the assignment and that it can again, each
  once per change, and each acknowledgement. The assignment names the
  node's tenant. Where the central inventory no longer knows the node, as where a row of
  `datanode` is deleted while the node is linked, the link ends, and `hub_link::Dropped` refuses
  the node's next hellos as unknown until the inventory knows it again, for as long as the hub
  runs. `Links` (`calls.rs`) holds the links that are up by node and implements
  `NodeCalls`: a call goes to its node's link, which sends it with its origin and what is left of
  its deadline of 30 seconds (`CALL_DEADLINE`), counted from the caller's question, and drops a
  call that waited in the queue past it. A call counts until the link drops it, at most 64 per
  node (`WAITING_AT_MOST`), 128 per tenant (`TENANT_CALLING_AT_MOST`), and 256 for all nodes
  (`CALLING_AT_MOST`); the link hands back the answer by its id;
  where the hello names the question for the health, the link asks for it once the link is up and
  every 60 seconds (`HEALTH_EVERY`), and `Links` keeps the report, the version of the hello, and
  whether the node is linked. The hello requires the role peer, as every kind the hub accepts from
  a node does; any other kind ends the link.
  Where the hello names the trap stream, the link reads it through `TrapForwarding`, one read at a
  time: from the position the hub's store holds for the node, at most 10,000 traps and 1 MiB
  (`TRAPS_PER_READ`, `TRAP_BYTES_PER_READ`), with the deadline of a read of the change stream. It
  keeps the answer's traps, sends the event of each, waiting while the receiver cannot be asked,
  and asks from the answer's last position once every trap is through, so it holds one answer
  per node. A node's refusal is logged and asked again after `STOPPED_LOOK_EVERY`; `Gone` is
  logged, and the link reads on from the position above which the node keeps its traps. A trap
  the hub cannot read is logged and dropped. The link ends, and logs why, where the answer to a
  read of either stream holds more entries than asked or more than 16 MiB of them, or where
  `Gone` of the trap stream names no position above the one asked from.
- **`imedge-adapter-php-hub`** — everything a node does only for the PHP hub
  ([ARC-php-schema-in-shared-crate](adr/ARC-php-schema-in-shared-crate.md)); so far
  `node.streamDbChanges` on the translation of `imedge-php-schema` (`stream.rs`), the routing
  messages and peer
  types of the PHP mesh (`mesh.rs`), the trust in the hub's CA and the transition mode (`trust.rs`),
  and the node's peer links in the PHP mesh (`link.rs`). `HubTrust` holds the trusted CAs and, among
  them, the PHP hub's CA, named by a document of its own or as the only CA. `TransitionMode` is the
  identity policy of the mesh: on, it takes a certificate without the node UUID as a URI, as the
  hub's CA issues every one, by its common name and as the peer role alone, and the link logs a
  warning; off, it is `Strict`. A link computes no identity of its own: it knows its peer by what
  the verifier handed on, and an outgoing link refuses a peer identified as another node than the
  one it opened for. `Mesh` opens links (`connect`, `keep_connected`, which reconnects
  after five seconds) and accepts them (`serve`, with a ten-second handshake, at most
  `HANDSHAKES_AT_MOST` (64) at once and `HANDSHAKES_PER_ADDRESS_AT_MOST` (8) of one source
  [an IPv4 address, or the /64 of an IPv6 address; an IPv4-mapped or NAT64 one counts as
  the IPv4 address the domain's `networks::judged` gives],
  dropping a connection beyond them at once, and resting after a failed accept) on tokio-rustls
  with the
  configurations of the PKI adapter, and joins a stream whose TLS is up (`join`). An incoming
  link that claims this node, or a node `keep_connected` links to, is refused. Each link reads and
  writes at once, so calls overlap both ways; each side sends the routing message first and learns a
  route to each node one hop beyond the peer, but none to a node it reserves, its own hubs among
  them, whose calls wait for the direct link. A link that is replaced, or whose routing exchange
  fails or times out, ends: its tasks stop and its connection drops. So does a link whose peer sends
  a frame of more than `FRAME_AT_MOST` (64 MiB), refused once its length arrives
  (`BoundedNetstringCodec` of `imedge-wire`), or reads so slowly that more than `QUEUED_AT_MOST`
  (64 MiB) of its own messages would wait for it; the log names the peer. A request whose `target`
  names another node goes on over its link or along a route under an id of that link and comes back
  under its own id, or is answered with -32004; only a peer with the peer role has its requests
  passed on, and never back over the link they came from. The messages carry no hop count, so the
  node bounds what circles along stale routes by its content, all but the id, over whichever link it
  comes: a request of which `PASSED_ON_SAME_AT_MOST` (8) passages wait for their response already,
  the reserved peers' counted apart from the others' as with the permits, is answered -32004, so
  that a loop ends after a few laps even where its caller sits on it, and a notification the node
  passed on within `NOTIFIED_REMEMBERED_FOR` (2 s, at most `NOTIFIED_REMEMBERED_AT_MOST` (1024)
  remembered) is dropped. At most `PASSED_ON_AT_MOST` (256) passed-on requests wait for their
  response at once, the reserved peers with `RESERVED_PASSED_ON` (64) of their own first, and the
  messages passed on wait in a share of each link's queue of their own: a request or notification
  enters it only up to `PASSED_ON_QUEUED_AT_MOST` (64 MiB), an answer up to
  `PASSED_ON_ANSWERS_QUEUED_AT_MOST` (64 MiB). A request beyond either bound is refused with -32005
  (`PASSING_ON_BUSY`), an answer beyond it replaced by that refusal, and a notification dropped, so
  that no peer ends a link to another node by what it has passed on, nor takes the room of the
  node's own messages. The mesh holds the share of passed-on answers of its links: `Mesh::new`
  takes the default, and `Mesh::with_answers_share` of the feature `testing`, which only the
  crate's own tests turn on, takes a smaller one for a test. That share is one budget per link,
  which the requests and the answers passed on for every peer fill together: a peer that fills
  it, such as with large answers passed back to the hub, has the other peers' requests to the hub
  refused as busy, and so delayed, until the hub
  has read it down. A request for the node itself, or for a node it answers for (`Mesh::answer_for`,
  its metric stores), reaches `Methods` with its `target` unchanged, on a thread of the blocking
  pool, so that a slow method holds up no other call. At most `HANDLERS_AT_MOST` (32) run at once; a
  call beyond them is refused as busy. The reserved peers, the node's own hub, have
  `RESERVED_HANDLERS` (8) of their own first. `Methods` check the role of the namespace first and
  refuse with -32003. They then apply the access class the namespace declares for the method
  (`Namespace::classes`): a method it does not name, or a local one, is not found, and one of the
  class `OwnHubs` is refused with -32003 to every peer but the node's own hubs, which `Methods` hold
  (`Methods::with_own_hubs`) and the mesh asks. No namespace checks the class again; one learns
  that its caller is an own hub from `call_from_own_hub`, as the change stream does. The routing
  answer names the nodes the mesh answers for beside its peers, as a PHP edge node names its worker
  processes, so that the hub routes their requests here. On its own the adapter grants
  `node.getName` and `node.getAvailableMethods` to the peer role and answers the name from the
  node's `NodeInfo`; `Mesh::offer` takes the namespaces the composition root hands in once the mesh
  is built, and returns the one it replaces. A namespace learns the calling peer
  (`Namespace::call_from`). `node.getAvailableMethods` lists each namespace's methods with their
  descriptions. `MeshPeerLinks` serves the port `PeerLinks` over the mesh: a call from a thread of
  the compat RPC runs on the mesh's runtime and waits for its answer. `tests/links.rs` holds the
  routing and the role check to nodes joined in memory. `translation.toml` maps each record type to
  its table, each field to its column with its JSON encoding, and the key to the key properties;
  `Translation::entry` writes the entry of a change as the PHP node's Redis tables do, a create with
  the row as the PHP node's JSON and its SHA-1 checksum, an update with the columns that changed and
  the key properties, a delete with the key; it writes the default of a NOT NULL column where the
  PHP node writes null, and withholds a record whose type has no table, such as those of BGP and VRF
  (`tests/withheld.rs`), and an update that changes no column. `Mesh::serve_change_stream` answers
  the hub's `node.streamDbChanges` to the peer role, before any namespace `node`
  (`Methods::offer_by_name`): null where no entry follows, at most 10,000 entries otherwise, ending
  before the entry that would take its JSON past `BYTES_AT_MOST` of `imedge-wire` (16 MiB), with
  one entry at least, so that its largest answer takes about a quarter of a frame; the position
  the node's own hub, a peer of `[mesh.peers]`, asks from becomes the stream's floor, and a target
  without an identity of its own reaches no hub. Its golden test replays the recorded walks
  through the scenarios and the translation and compares the entries with those the PHP node wrote;
  a test holds the tables and columns to the schema description. Its changes stand in commits of
  their own (`docs/CONVENTIONS.md`). A structural test in `imedge-node` fails when the `src/` of
  another crate, or a scenario, names a table of the schema, a method only the hub calls, or a
  routing message or peer type of the PHP mesh; a table named by one plain word, `tenant` or
  `datanode`, counts only quoted or after an SQL keyword such as `FROM`, so that the glossary's
  *tenant* stays free; the framing and the JSON-RPC forms are shared code
  in `imedge-wire`. Its test `tests/mesh.rs` passes the recorded peer link of the contract suite
  through the framing, the forms, and the routing messages, and, against a PHP node of
  `php-mesh.py`, runs a test client built from the protocol description. `php_node.rs` reads what
  the migration takes over from a PHP edge node, `rows.rs` takes the rows that node wrote to the hub
  back into records, and `compare.rs` with the program `imedge-shadow-compare` compares a PHP and a
  Rust edge node in the shadow operation (*How it runs*).
- **`imedge-node`** — the composition crate of the edge and the program `imedge`. It reads the
  configuration file, refuses the roles hub and all-in-one and an edge node that holds hub-only
  settings, wires the adapters of the role edge in `composition::run`, and translates the
  configuration of a PHP node (`import-php`). It runs the role edge alone
  ([ARC-roles-and-protocol-crates](adr/ARC-roles-and-protocol-crates.md)), so its collectors are
  plain dependencies, built into every build. The program refuses a configuration of the role hub,
  naming `imedge-hub`, and one of the role all-in-one, naming both programs; `init` writes neither.
  `import-php` and `migrate-php` refuse a PHP node with a hub-only feature, enabled or configured,
  and the roles hub and all-in-one, naming `imedge-hub switch` and `imedge-hub migrate-php`; with
  `--beside-hub` they import the edge part of a PHP node of the role all-in-one, leaving out the
  hub-only features, with the socket `/run/imedge-edge/node.sock`. The Cargo feature `php-hub`,
  on by default, alone pulls in `imedge-adapter-php-hub` and `imedge-wire`: `peer_links.rs`,
  `stream_view.rs`, `migrate_php.rs`, the PHP trust
  of `[mesh]`, the command `migrate-php`, and `csr`, `certificate`, and `trust` for the mesh stand
  behind it. A
  build without it refuses a configuration with `[mesh]` at load, naming the feature, opens no peer
  link, and its compat RPC shows no change stream; such an edge node polls and stores locally,
  and links to the Rust hub alone, if to any. `[hub-link]` names the Rust hub by `address` and
  `uuid`, with the node's certificate and key of the hub's CA and the CA it trusts there, which
  `certificates.rs` keeps for the commands `csr`, `certificate`, and `trust` with `--hub-link`,
  in any build; at the start it refuses the key of either link, and a pending key of the renewal,
  where its group or others may access it, naming the file and its mode (`node_alone`), before
  the key is read;
  `hub_link.rs` joins the PKI adapter's TLS 1.3, under the strict identity policy alone, to
  `imedge-adapter-hub-link`, on a runtime of its own beside the peer links, which it shares
  nothing with, and hands it the state store, whose change stream the hub reads, and, while the
  node follows that hub, the targets it polls, which the hub's assignment replaces, and
  `Answering` over its metric stores, its discovery, the fill of its queue of measurements, and
  the `SnmpManagement` of its targets, which answers the hub's calls and questions for its
  health. `[node] followed-hub` names the followed hub, the Rust hub of `[hub-link]` or a PHP hub of
  `[mesh.peers]`; without it the node follows the PHP hub while `[mesh.peers]` names one, else the
  Rust hub. `[node] accepted-hub` records the operator's acceptance of the Rust hub the node
  follows (API-hub-link-protocol §18): `Config::peer_mesh` and `Config::php_hubs` are
  then empty, so the node opens no peer link and keeps no floor of the PHP hub. `Config::retention`
  gives the retention of `hub_stream.rs`, which `Following` holds and a thread applies every 10
  minutes; the hub link, the PHP-hub adapter's methods, and that thread read it at each use, so that
  the followed hub changes while the node runs. `hub_command.rs` serves the commands `hub follow`
  and `hub accept`: each changes one line of `[node]`, checks that the new file loads to the old
  configuration with that setting alone changed, and replaces the file atomically with its owner,
  group, and permission bits, without a setuid, setgid, or sticky bit, through the directory the
  walk of `no_follow` opened (`replace_named`). It reads the file through the same walk before it
  acts on it (`read_named`). It follows no link on the way or in the file's place, and run as root
  it refuses a directory there that every user may write to without the sticky bit, or that a user
  other than root and `imedge` owns (SEC-root-commands-walk-and-give). Before it names the PHP hub,
  it compares the node's oldest kept position with the PHP hub's floor, read from the running node
  or, read-only, from the state store of a stopped one (`imedge_adapter_store::kept_positions`). A
  running node takes the
  change through the local methods `node.getHubSettings` and `node.reloadHubSettings`
  (`HubControl`), which `hubs.rs` serves:
  it takes the two settings from the file into the configuration it started with, refuses a hub that
  configuration does not link to, checks the positions once more, ends the link to the PHP hub it
  starts following, which then sends its targets again, and at the acceptance has the peer links end
  every link and open none again. The compat RPC answers `node.reloadHubSettings` to root and the
  node's own user alone, by the peer credentials of the connection, and `node.getHubSettings` to the
  socket's group; both are recorded as Rust-only additions under `rustOnly` of the contract's
  `cases/methods.json`. A node whose file names the PHP hub as followed, where an entry above the
  PHP hub's position is gone, starts anyway and logs an error naming both positions;
  `node.getHubSettings` shows the gap as `phpHubMisses`. It opens the metric stores under
  `[metric-stores."<dir>"]`, each named and identified by the settings the import of the PHP store
  carried; the measurements go to the store the setting `metricStore` of the snmp feature names, or
  to the only one. `[rrd]` names rrdcached, rrdtool, and rrdtool's locale and time zone. The Cargo
  feature `bench`, which no package carries, lets a configuration hold `[bench]`: SNMP targets with
  a community in plain text, polled through `SnmpPollCollector` and the SNMP adapter for the
  benchmark (Q-4 forbids that credential on a node); where it names `credential`, its targets with a
  UUID go to the node's targets as a hub would hand them, which the contract fixture `rust-node.py`
  uses. They do not survive a hub that owns the node: its `snmp.setCredentials` and
  `snmp.setKnownTargets` replace them with the rows its database assigns to the node, so
  `rust-node.py --mesh` writes those rows first. `snmp_targets.rs` wires the SNMP adapter's port to
  the application's `SnmpTargets`, which serves the targets an edge node is handed, and its sweep to
  discovery; when the targets change, the root has the metric stores report the RRD files of a
  target named anew. `[snmp] php-scenarios` limits the node to the scenarios of `generic`. `[snmp]
  allowed-networks`, a list of IPv4 and IPv6 prefixes such as `["10.0.0.0/8", "2001:db8::/32"]`,
  names the networks the node may send a stored credential to (`AllowedNetworks`); a prefix with
  bits set beyond its length, an IPv4-mapped prefix, or more than 1,024 are refused at load with the
  reason. Absent, the node sends a credential to any address, as the PHP node does, and an edge node
  warns once at start; an empty list allows no address. `import-php` and `migrate-php` write no such
  setting. The allowed networks protect only in part: a node cannot tell who asked a call that its
  own hub passes on, so any caller the hub admits reaches every address inside them; a check of a
  call at its origin waits for the protocol of step 2. `[traps]` names the UDP address the node
  listens on for the traps and informs of its targets (`listen`) and how many traps of each target
  it keeps (`per-target`, 1,000 by default). Without the section the node listens for none and lists
  none. The module `traps` of `composition.rs` starts the SNMP adapter's receiver with the engine
  file beside the state store, on the socket `traps` that systemd passed, else on `listen`, and a
  writer thread that takes the queue of `TrapIntake` to the state store. A thread trims the traps as
  the node starts and every 10 minutes, with the default bound per target where `[traps]` is
  missing, so no trap an earlier configuration kept outlives 72 hours. It logs the counts of
  `TrapCounts` when they changed. The receiver stops first at shutdown, so the writer drains what
  was acknowledged. Traps stay on the node: no method of the compat RPC lists them, and the change
  stream holds none, so the PHP hub reads no trap, and the hub link offers no trap stream yet. The
  unit `packaging/imedge.service` grants no capability, since rrdcached and rrdtool would inherit
  it. Port 162 comes from the socket unit `packaging/imedge-traps.socket`, which systemd binds and
  passes to the service by the name `traps`; the installation leaves it disabled, and the operator
  moves the port by a drop-in of the socket unit
  ([OPS-systemd-passes-one-trap-socket](adr/OPS-systemd-passes-one-trap-socket.md)). While it
  listens, a trap starts the service again, so the node stops only with the socket unit first.
  `peer_links.rs` joins the PKI adapter to the PHP-hub adapter's mesh from `[mesh]`: the trusted
  CAs, the PHP hub's CA among them (`transition-ca`, or the only trusted CA; several CAs without it,
  or one outside them, are refused at load while the transition mode is on), the node's certificate
  and key under `/var/lib/imedge/pki/` by default, the transition mode, on by default through step 1
  and holding for the hub's CA alone (`link_tls`), the PKI adapter's `server_name` for the links the
  node opens, and in `[mesh.peers]` the node UUID each address of `node.connections` must present; a
  connection without one is refused at load, and peers with the transition mode off draw a warning
  there. A peer UUID under two addresses, or the node's own, is refused at load, and the configured
  peers, the node's own hubs, are reserved from the start, as `Methods` hold them. Unlike a PHP
  node, the node never reaches a peer of `[mesh.peers]` through another peer: while the direct link
  is down, its calls for that peer fail as for an unreachable target. The same module serves the
  certificate commands the command line keeps from the PHP node: `csr`, which makes the key where it
  has none, `certificate`, which stores a certificate of this node alone, and `trust`, which refuses
  a second CA while the transition mode is on and `transition-ca` is not set, and prints the SHA-256
  fingerprint of each CA it adds. Without `--hub-link`, `main.rs` refuses the three run as root
  before they read anything, since they reach the files of `[mesh]` by path
  (SEC-root-commands-walk-and-give). With `--hub-link`, run as root, the three give the files they
  write to the service user `imedge` and refuse a directory that user cannot write to, through the
  walk of `enroll`. `enrollment.rs` serves the command `enroll`, in any build: it
  reads the token from standard input and enrolls at the address `--address` or `[hub-link]` names,
  trusting the CA of the token's fingerprint and the hub of the token's UUID alone, which
  `[hub-link]` must name where it exists. It refuses files of `[hub-link]` that are those of
  `[mesh]`, which stay untouched. Before it sends the request, it keeps its new key as
  `<key>.pending` (0600) beside the key of `[hub-link]`, or of `--pki`, and a later run sends that
  key again, so that a run whose answer was lost ends with the same certificate. It checks that the
  certificate carries the node's UUID and new key and that that CA issued it, and writes the CA
  certificate and the certificate, each synced and renamed. Where the configuration has no
  `[hub-link]`, it then adds the section with the hub's UUID, and keeps the file as it was where it
  does not load. It reads the configuration before it sends the token, and reads, replaces, reads
  back, and restores it, through the walk of `no_follow` (`Config::read_named`, `replace_named`),
  so it follows no link there and keeps the file's owner, group, and permission bits; run as root,
  it refuses a directory on the way that the two directory rules refuse, trusting `imedge`
  (SEC-root-commands-walk-and-give).
  It renames the pending key into the key's place last, so a rerun finishes a run
  stopped at any point. It opens each directory from `/` with no link followed and reads, writes,
  and renames the files through it (`no_follow::replace_at`, `rename_at`), so a directory swapped
  for a link meanwhile leads no write elsewhere. Run as root, it gives the service user `imedge`
  only what its walk made, through the walk module `no_follow` (SEC-root-commands-walk-and-give):
  the pending key and the certificates, so that the renewal replaces them as that user, and the
  directory of a file where it made it, of mode 0755, or where it finds any directory of root's
  there empty, whose mode it keeps; a directory further out stays root's. It refuses a pending key
  of root's and an existing key of root's, naming the `chown`, and sends a pending key of the
  service user's again. Before it writes anything, it refuses a
  directory on the way that user cannot enter, and one it writes to that that user cannot write
  to, and it checks that again on the descriptor it writes through. It refuses a directory of its
  walk that every user may write to without the sticky bit, naming the `chmod`, in both passes
  (SEC-root-commands-walk-and-give). It refuses one, too, that a user other than root
  and the service user owns (SEC-root-commands-walk-and-give).
  `renewal.rs` is the
  composition's `Renewing` of the renewal over the hub link, over the files of `[hub-link]`: it
  makes the new key and writes it as the pending key before its first request, asks with that key
  until a renewal keeps a certificate of it, also after a restart, keeps a renewed certificate only
  where the CA of `[hub-link]` issued it for the node's UUID, the new key, and the current roles,
  valid now within the CA's `CLOCK_SKEW` and outlasting the current one, and writes the certificate
  and the key in the enrollment's order. `hub_link.rs` first takes up a pending key that holds the
  certificate's key where the key does not (`finish_pending`), as a renewal stopped between its last
  two writes leaves it. The command `rpc`, as the PHP node's, calls a method of the running node, or
  through it of another node, over the local socket, or over one `--socket` names without reading
  the configuration. Without `--socket`, it reads the configuration through the walk
  (`Config::load_named`), as `csr`, `certificate`, and `trust` do, with or without `--hub-link`;
  run as root, `main.rs` looks up `imedge` (`owner_as`) for the walk to trust beside root, for
  `rpc` and the three with `--hub-link`
  (SEC-root-commands-walk-and-give).
  The composition root builds the node's `NodeInfo` once and hands it to the
  compat RPC and to the PHP-hub adapter's methods. Each method an adapter offers carries its access
  class (`imedge_app::peer::Access`) beside it: `Local`, on the local socket alone; `PeerRole`, over
  a link to every peer of the peer role; or `OwnHubs`, over a link to the peers of `[mesh.peers]`
  alone. The compat RPC declares the classes of its methods in their tables (`CompatRpc::classes`),
  the PHP-hub adapter those of its own (`link::classes`), and the composition root keeps no list.
  `serve_compat` wraps the compat RPC's handlers of the methods that are not `Local`, over `node`,
  `metrics`, `rrd`, `metricStore`, and `snmp`, as namespaces of the mesh under the peer role, the
  role the PHP hub holds. Its methods of the class `OwnHubs`, which change a metric store or the
  node's SNMP state, answer only the peers of `[mesh.peers]`; so do the hub's `snmp.setCredentials`
  and `snmp.setKnownTargets`, which the PHP-hub adapter serves by name beside the namespace `snmp`
  (`Mesh::serve_snmp_targets`). Of the hub's credentials it takes each row it can use and answers
  `true`; it logs each other row by its credential's UUID and the reason, and polls no target that
  names it, so that the hub goes on to send the targets. Of the hub's targets it logs each outside
  the allowed networks once, with the method and the link. The structural test
  `crates/imedge-node/tests/access_classes.rs` fails on a method the adapters answer without a
  class, and on a method whose class differs from its frozen table. It has the mesh answer for each
  metric store, so that Icinga Web 2 beside the PHP hub reaches the node and its graphs through the
  hub. It opens the state store at `[node] state` and hands its change stream to the PHP-hub adapter
  and to the compat RPC, which shows it through `stream_view::HubEntries`, the PHP-hub adapter's
  entries; neither adapter knows the other, and a namespace another adapter holds already stops the
  start. `tests/compat_over_links.rs` holds that with a Rust node in the hub's place.
  `tests/peer_links.rs` holds the links over TCP among Rust nodes of a CA of tests, the program's
  own links, and the PHP hub's certificates; `tests/php_hub_peer_link.rs` puts a Rust node into the
  mesh of the hub and edge node of `php-mesh.py`. The program links rustls on `ring`, so the aarch64
  release build compiles the C code of `ring` with clang (`CC_aarch64_unknown_linux_musl`).
- **`imedge-adapter-sqlite`** — the central database of the hub in SQLite
  ([DAT-central-store-own-schema](adr/DAT-central-store-own-schema.md)), behind the port
  `InventoryRepository`. `SqliteInventory::open` takes the lock file `inventory.lock` in the state
  directory, which keeps a second hub out and names the database, creates `inventory.db` with mode
  0600, and runs the project's migrations under `src/migrations/` through the migrator of `sqlx`.
  The schema keeps every entity and tenant column of the central schema in the domain's words:
  a table each for tenants, nodes, targets, credentials, places, racks, and reference data, and
  the records the change streams write in `inventory_records` by node, target, record type, and
  key, with the tenant of the target, their key and fields JSON objects in the record's order
  (migration 2), and an identifier of each record with the mark whether its tenant is recorded:
  a record of a target the hub did not know has none, apart from the default tenant (migration
  3). Migration 4 adds the secrets of a credential, each sealed, the key check, and the column
  `shared` of the lifecycles and the environments: the hub's own schema records which ones are
  shared, since the PHP hub's schema names no tenant for the defaults; the five default lifecycles
  and the three default environments are shared, and a row of no tenant that is not shared is the
  default tenant's. Migration 5 makes the credentials, the lifecycles, and the environments anew,
  with the rows that name them kept aside meanwhile, so that a name is unique among the objects of
  one tenant, the default tenant's sharing its names with the shared ones, and triggers refuse a
  lifecycle or an environment of a tenant that takes a shared one's name. Migration 6 compares
  these names regardless of ASCII case, by `lower(name)` as for the nodes. Migration 7 adds
  `hub_metric_files`, the files of the hub's own metric stores with their measured instance, layout,
  matched target, and recorded tenant; `metric_files.rs` implements the port `PerformanceFiles` over
  it, and `record_metric_file` records a file the receivers have not written yet, for the import of
  a PHP hub, or records the tenant of an open file the receivers wrote before, other than the
  default tenant. A deleted tenant's
  files become no one's for good (`tenant_lost`). Migration 8 adds `hub_traps`, each trap of the
  trap streams once by node and position with its target, and `hub_trap_streams`, the position of
  each node's trap stream up to which the hub kept and forwarded every trap, which only rises;
  `traps.rs` implements the port `HubTrapStore` over them. It keeps a trap only where the hub
  knows its target with the node's tenant, and then drops of each target the oldest past 1,000
  and every trap received more than 72 hours before, the edge's default bounds. Migration 9 makes
  the sites anew, so that the name of a site is unique among the sites of its tenant regardless of
  ASCII case, as the names of credentials are, and allows one placement of a rack in a facility
  and one of a device in a rack. Migration 10 makes the discovery rules and candidates anew, so
  that the name of a rule is unique among the rules of its tenant regardless of ASCII case and a
  candidate's credential is a checked reference, gives each row of the reference data an
  identifier of its own, and keeps every row. A test reads the schema description and holds the
  map.
  `import.rs` writes the snapshot of an import of a PHP hub (`SqliteInventory::import`, ticket 20 of
  the hub): `held` refuses a database that holds inventory, naming the rows of each table, the row a
  first start of the importing hub wrote for itself counting as none and going, and `refuse_held`
  checks the same before the source is read; the snapshot goes into one transaction with the foreign
  keys deferred, whole or not at all, each secret of a credential sealed through `create_as` as the
  REST interface seals it, each node at its stream position, each object with its UUID and tenant;
  the drawing of a facility keeps its SHA-1 checksum as lower-case hex. The files of the hub's own
  metric store go to `hub_metric_files` as not yet written (`imported`): the tenant of the target of
  their device where it exists, the default tenant where the device is a UUID of version 5, of a
  host name that is no UUID, and none otherwise. `tests/import.rs` holds the sealing, the refusal of
  a second import, and a snapshot that fails whole.
  `resources.rs` offers the port `ResourceRepository` of the REST interface: the nodes, the
  targets, the credentials with only whether each secret is set, the lifecycles and environments,
  shared or of a tenant, the inventory records by kind, and the written files of the hub's own
  metric stores as the kind `own-metric-file`, each of its recorded tenant or no one's, and the
  traps as the kind `trap`, newest first where the others are listed by identifier, filtered by
  the fields a list names; it writes the targets, the credentials, and the lifecycles and
  environments, and a deleted target takes its inventory records and its traps with it, so a
  later target of its identifier reaches none. It reads and writes the places, racks, and devices
  of a tenant too (`resources/places.rs`), each a row of its own table: the placement of a rack in
  a facility as a row of `facility_racks`, which carries the rack's tenant, and of a device in a
  rack as a row of `rack_devices`, each read with its object and replaced by a write that names one
  of its fields, and the map drawing of a facility once in `drawings` by the SHA-1 of its text,
  deleted once no facility names it. It reads and writes the discovery rules and candidates of a
  tenant (`resources/discovery.rs`), reads the four tables of reference data as shared kinds
  (`resources/reference.rs`), and reads the RRD files as the kind `metric-file`
  (`resources/files.rs`): the inventory records of type `metric_file` of the edge nodes and the
  written files of the hub's own metric stores as one kind, each of the tenant the hub recorded at
  its first arrival or no one's, with its data sources, their labels, and its archives by their
  place in the file. A deleted target keeps its RRD files, which stay their tenant's, and a deleted
  tenant leaves its files no one's. A write runs in one transaction of the writing
  connection (`write`); a name another object of the tenant or a shared one holds, and a delete
  of an object others still name, are conflicts, which `imedge_app::resources::conflict` marks.
  It also serves the tenants the hub's command manages, and (`administration.rs`) creates and
  changes the shared lifecycles and environments, refusing a name that an object of the kind of
  any tenant or a shared one holds regardless of case and naming it with its owner, and moves a
  node to another tenant only where no target or candidate of another tenant names it. The RRD
  files the hub kept of a deleted target do not hold a node back, since the hub deletes none of
  them: a proposed deviation, for the maintainer, that after a move the old tenant's kept files
  name the node of another tenant, and its reads of their measurements answer as for missing
  files; nothing of them reaches the new tenant. "Regardless of case" is SQLite's `lower()` in
  every unique name index since migration 6 and in that check, which folds ASCII letters alone; a
  proposed deviation from the maintainer's decision 32, since MariaDB's collations of the PHP hub
  fold `Büro` and `BÜRO` into one name, which the hub keeps apart. `configuration.rs` is the
  `ConfigurationSource` of the distribution: in one read transaction, a node's tenant, its targets
  with their lifecycles and the health of their records, its candidates, and the credentials they
  name with their secrets opened; a test holds its tables to `CONFIGURATION_READS`. `seal.rs`
  seals each secret of a credential with AES-256-GCM of `aes-gcm` under the key of the
  credentials, the file
  `keys/credential.key` of the state directory, mode 0600 in a directory of mode 0700
  ([SEC-hub-credential-key-in-file](adr/SEC-hub-credential-key-in-file.md)): a sealed value holds
  the key id, a random nonce, and the ciphertext, bound to the credential, the field, and the key
  id. `open` creates the key only where the database expects none, refuses a key that is missing,
  does not open the key check, or is open to others, naming the file and the expected key id,
  and finishes a rotation that broke off by the key check; `rotate_credential_key` seals every
  secret anew in one transaction, renames `keys/credential.key.next` over the key, and then
  rewrites the database with `VACUUM` and empties its WAL, failing where a reader keeps the WAL,
  so that no value sealed with the old key stays in a free page; an `open` that finishes a
  rotation does the same. The writer runs with `secure_delete`, so a changed or deleted secret
  leaves no ciphertext in a free page either. A key file or directory root creates goes to the
  owner of the state directory, the hub's user, as the lock file does.
  `streams.rs` writes a
  batch of the change streams in one transaction on the writing connection, each entry in a
  savepoint: a create of a record that exists keeps it, an update or a delete of one that does
  not exist changes nothing, and an entry whose record of an RRD file names a definition the node
  has not written (`metric_file::requires` of the domain), or that fails otherwise, stops its
  node's stream with the error, at the position before it. One writing connection runs WAL with
  `synchronous=FULL`, a pool of reading connections serves the reads, and both run on a tokio
  runtime of the store's own behind the blocking port. A backup is `VACUUM INTO` a new file of
  mode 0600 on a reading connection; `back_up_stopped` refuses a directory without a database,
  takes the lock, stages the copy in the state directory, copies it into a file it creates, and
  returns the key id the copy's credentials need; no backup copies the key.
  A lock file root creates goes to the owner of the state directory. The bundled SQLite is
  compiled with `SQLITE_OMIT_LOAD_EXTENSION` by `LIBSQLITE3_FLAGS` in `.cargo/config.toml`, which
  a test holds.
- **`imedge-adapter-php-mysql`** — the central database of the hub in MySQL mode: the database of
  the PHP hub, schema `inventory-feature` at version 14 or 15
  ([DAT-mysql-mode-ends-with-rest](adr/DAT-mysql-mode-ends-with-rest.md),
  [ARC-php-schema-in-shared-crate §6, §7](adr/ARC-php-schema-in-shared-crate.md)), behind the
  ports `InventoryRepository` and `ConfigurationSource`, on `sqlx` with its pure-Rust MySQL client
  over the Unix socket or TCP, the latter with TLS that verifies the server but to the loopback.
  `SchemaRows` of `central_rows.rs` implements the port `CentralSchema` of the comparison of the
  shadow operation by the translation of `imedge-php-schema`, each value as text.
  `MysqlInventory::open` reads the version of the schema, refuses any other and a database
  without the schema, and never migrates it. It then takes the PHP hub's single instance lock in
  `lock.rs`: under the named lock `imedge-hub.instances` of the server it refuses while a record of
  the table of instances is fresh, without a stop time and refreshed within 60 s, a PHP hub's
  included, naming its host, user, process, and age; otherwise it removes the stopped and stale
  records and records the hub, refreshes its record every 3 s on a thread of its own, and sets its
  stop time on a clean stop. Where its record is gone, the hub looks again under the named lock:
  where another hub's record is fresh, it has lost the lock, calls the hook `OnLost` it was opened
  with, and records nothing; otherwise it records itself again. Each refresh, look, and record of
  the stop waits at most `ANSWERED_WITHIN` (15 s) for the database, so that a database that does
  not answer holds up no stop for longer. Nodes, the hub itself included, register in the table
  of nodes as the PHP hub registers them, with the UUID's 16 bytes, the default tenant, and the
  stream position `0-0`; a known UUID keeps its row and its name, and a name another node holds,
  compared without case, is refused, naming that node. `streams.rs` writes the change streams as the
  PHP hub does: each entry of a batch in a savepoint of the batch's transaction, translated by
  `imedge-php-schema` into an insert of the whole row, an update of its other columns by its key,
  none for a row of no other column, or a delete by its key; a create of a row that exists keeps the
  row, logged; an entry it cannot write, a record type without a table among them, rolls back to its
  savepoint and stops the node's stream before it with the error in `datanode.db_stream_error`, the
  position stored in the same transaction, which reads each node's row locked, so that an operator's
  clear is not written over. `every_nodes_records` reads the inventory back from the tables, a row
  as the record it stands for, the target's tenant from `snmp_agent`, of every node, since the
  schema keeps no node of a row; the port's read by node is refused. `open` refuses a server that
  may lose a commit, naming each setting with its value and the value it needs, or the setting it
  could not read: `innodb_flush_log_at_trx_commit` other than 1, or `sync_binlog` other than 1 with
  the binary log on. `configuration.rs` is its `ConfigurationSource`: in one transaction, a
  node's tenant from `datanode`, its targets of `snmp_agent` with what their lifecycle enables and
  their health of `snmp_target_health`, its discovery candidates, and the credentials they name,
  the community or the user from `security_name` and the tenant from the column of migration 15
  by name; it reads the plain-text secrets of a credential of the node's tenant alone, so no
  secret of another tenant passes through the hub's memory. `tests/configuration.rs` holds it and
  the selection to the tenant rules at versions 14 and 15.
  `src/testing.rs`, under the feature `testing`, starts a MariaDB server of a test of its own on a
  Unix socket in a temporary directory, through `setpriv --pdeathsig KILL` where installed, with
  server options of the test where it asks, stops the servers that dead test processes left behind,
  and builds the central schema from `schema/php-hub/central-schema.md`, read at run time, with the
  foreign keys and the timestamps the description names; `tests/mysql.rs` and `tests/streams.rs` run
  the adapter against it.
  `import/` reads the database for the import into the hub's own store (clauses 9 to 12 of
  [DAT-central-store-own-schema](adr/DAT-central-store-own-schema.md), ticket 20 of the hub): on one
  connection, `START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY` at REPEATABLE READ and a
  rollback at the end, so that the ingest of a hub on the same database goes on and the snapshot
  holds each node's stream position with the rows it wrote. It reads the tenants, the nodes, the
  classification with the five default lifecycles and three default environments as shared, the
  credentials, the targets with their addresses in the canonical form, discovery, places, reference
  data, the records through the translation of `imedge-php-schema`, and the RRD files with their
  archive sets and data source lists, each definition checked against its UUID of version 5. What
  the store cannot keep is refused and nothing is written: two names of one tenant differing in
  case, a tenant's name of a shared lifecycle or environment, a reference to a missing object the
  store keeps as a foreign key, a second placement of a rack or a device, a range with one end of
  each family, ranges of one family that overlap otherwise than as exact copies, naming both source
  rows, a drawing whose checksum does not match, a definition whose UUID does not, a node named as
  the importing hub under another UUID (`Options::hub`), a target or candidate of a tenant the
  database does not hold on a node of that same tenant, and a store of `Options::left_out_stores`
  of which the database holds no RRD file (`ImportError::NoStore`). What it keeps otherwise is
  reported per table: references of a tenant's object to one without a tenant, counted;
  references across tenants, each with both objects; objects of a tenant the database does not
  hold, counted, which no token reaches and the distribution hands to no node of another tenant or
  without one; a passphrase
  of fewer than 8 or more than 64 octets, naming the credential and neither the secret nor its
  length; IPv6 ranges whose ends are both IPv4 mapped, written as `ipv4` and counted, and exact
  copies of a range, left out and counted; records of a target without a node, left out and counted;
  the RRD files of a store `Options::left_out_stores` names, the PHP hub's own in shadow operation,
  left out and counted, since no node's stream holds them and the Rust hub writes its own;
  a credential or rack table without `tenant_uuid`, read as the default tenant's; a tenant of the
  node of the importing hub's own UUID, which the import leaves out, as the hub records itself
  without one. The countries' ranges are decided in one pass after their sort. `Object` of the
  snapshot and `Database` show no secret to `Debug`. `tests/import.rs` reads a database of version
  14 and one without the schema.
- **`imedge-adapter-admin`** — the admin socket of the hub
  ([API-mysql-hub-serves-local-socket §1](adr/API-mysql-hub-serves-local-socket.md)): bound with
  mode 0600, refused where a live process answers, removed when the hub stops. A line of request
  and a line of answer, each bounded; its request `backup` has the hub write the copy
  into its state directory through the port and send it, with a line `wait` each second until
  the copy is written. `request_backup` keeps it where the command names, written beside it into
  a file of the run's own and renamed once whole, so the command opens no database file. The
  requests `stream` and `clear-stream` show and clear the error that stopped a node's change
  stream (`request_stream`). The requests `tenants`, `tenant-create`, `tenant-rename`, and
  `tenant-delete` manage the tenants, and refuse to delete one that holds an object or a token
  ([API-versioned-rest-management §5](adr/API-versioned-rest-management.md)); `token-issue`,
  `tokens`, and `token-revoke` manage the API tokens (`request`). `tokens.rs` keeps them in the
  token file `api-tokens` of the state directory, mode 0600, apart from the database: per token
  its id, tenant, role, the SHA-256 hash of the 32 random bytes the hub shows once, and the
  expiry of a token issued with a lifetime
  ([SEC-rest-tls-and-tenant-tokens](adr/SEC-rest-tls-and-tenant-tokens.md)). An expired token is
  refused as a revoked one is, and `tokens` marks it. The requests `lifecycles`, `environments`,
  `lifecycle-create`, `lifecycle-change`, `environment-create`, and `environment-change` manage
  the shared lifecycles and environments
  ([API-versioned-rest-management §15](adr/API-versioned-rest-management.md)), and `node-move`
  moves a node to another tenant; where the socket holds the point of the distribution
  (`with_distribution`), each committed write of a lifecycle and each move passes it once, as a
  write over REST does
  ([API-versioned-rest-management §22](adr/API-versioned-rest-management.md)). A request line
  holds up to 2,048 bytes, room for the longest tenant name of 255 characters. A backup sends the
  token file after the copy of the database, as a second file the command keeps beside it, and
  closes with a line `key <id>`, the key id the copy's credentials need. Where the socket holds
  the hub's CA (`with_certificates`), a backup sends `ca.fingerprint` as a further file, never a
  key of the CA ([SEC-hub-ca-one-online-key §14](adr/SEC-hub-ca-one-online-key.md)); `ca-sign`
  has the CA issue a node certificate, from a request in base64, with the roles it names, and
  `certificates` answers the overview of the certificates.
  `enrollment-issue`, `enrollments`, and `enrollment-revoke` manage the one-time tokens of the
  enrollment
  ([SEC-tokens-name-node-until-switch §3](adr/SEC-tokens-name-node-until-switch.md)) in the
  same token file, as lines `enroll`: the id, the tenant, the roles, the node or none, the SHA-256
  hash of the 32 random bytes of the secret, the expiry, 24 hours by default and 7 days at most, and
  once used the digest of the key, the node, and the certificate issued, so that the node that
  repeats its request with that key after a lost answer receives the same certificate. A used token
  cannot be revoked, and a line is deleted 7 days past its expiry, at a read of the enrollment
  tokens or the hub's prune each minute.
  The file is replaced by a synced file renamed into place, and the directory synced. Each token
  names the hub's node UUID beside the CA's fingerprint, which `with_certificates` takes.
  `with_switch_mark` takes the mark of the switch, `[hub] switched`, which the hub reads at its
  start; without it, `enrollment-issue` refuses a token that names no node, naming the rule, and
  issues nothing
  ([SEC-tokens-name-node-until-switch §3](adr/SEC-tokens-name-node-until-switch.md)).
  `TokenFile` implements the port `EnrollmentTokens`, comparing the hash in constant time; a tenant
  with an unused enrollment token cannot be deleted.
- **`imedge-adapter-rest`** — the REST interface of the hub
  ([API-versioned-rest-management](adr/API-versioned-rest-management.md), on `axum` and `utoipa`
  by [OPS-one-crate-per-port §7](adr/OPS-one-crate-per-port.md)). Each object type is a
  resource description, as data (`description.rs`): its fields and their types, its reference
  fields, its tenant binding (own tenant, through a parent, shared, or own and shared), the roles
  that read and write it, its operations, its filters and those a list must name, its validation
  rules, and its extensions
  of [API-versioned-rest-management §21](adr/API-versioned-rest-management.md): write-only
  fields and the distribution hook. A field is a text, an integer, a number with a fraction, a
  flag, an object, or a reference. A validation rule is a rule of one field or a requirement
  across fields: where one field holds one of some texts, or is set at all, others must be set.
  The registry checks the descriptions as a whole. The generic core (`core.rs`) derives list with
  filter and paging, get, create, update, and delete from a description, with the role check, the
  tenant check, and the rules of references of
  [API-versioned-rest-management §17](adr/API-versioned-rest-management.md), over the port
  `ResourceRepository` of
  `imedge-app::resources`; an object of another tenant, and a reference to one, answer as a
  missing one. A write checks its object and its references and writes in one transaction of the
  repository's `write`, and passes the point of the distribution once it is committed, where its
  type declares the hook; no answer holds a write-only field, and a read shows of each only
  whether it is set, as `<field>-set`. A requirement is checked against the object as the write
  leaves it, and its refusal names the field. Only an error the repository marks as a conflict
  answers 409. `http.rs` routes exactly the
  operations the registry offers and the OpenAPI document, which `openapi.rs` generates from the
  registry, a write-only field marked `writeOnly` and absent from an object as read; a request's
  tenant and role come from its bearer token through the port `TokenAuthority`. The hub's
  registry (`hub.rs`) holds the nodes and the inventory records, read-only, a record bound through
  its target, and the targets, the credentials, whose community and passphrases are write-only
  and which require what a node needs to poll with them (the user of SNMPv3, the community of
  SNMPv1 and SNMPv2c, the protocols and passphrases of their level, passphrases of 8 octets),
  and the lifecycles and environments, own and shared, all writable, and the traps the hub read
  from its edge nodes, read-only, bound through their target, listed newest first and filtered by
  `target` and `node`, where a list must name `target`, so that no list reads the traps of every
  target at once; the nodes, the targets, the credentials, and the lifecycles declare the
  distribution hook. Its module `hub/places.rs` adds the addresses, sites, facilities, vendors,
  rack and device models, racks, and devices, each bound to its own tenant and written by the role
  `admin`, none with the hook: a facility holds its map drawing as its field `drawing`, a rack its
  placement in a facility and a device its placement in a rack as their fields `facility` or
  `rack`, `units`, and the offsets, which requirements keep whole, and the devices of a rack list
  by their filter `rack`. Its module `hub/discovery.rs` adds the discovery rules and candidates,
  bound to their own tenant and written by the role `admin`, a rule's settings a JSON object as
  text, a candidate naming its rule, node, and credential, and only the candidate with the hook;
  `hub/metric_files.rs` the RRD files as the type `metric-file`, read-only and bound through their
  target, reached by the tenant the hub recorded for each, its data sources and archives as
  fields; and `hub/reference.rs` the blocks of MAC addresses, the postal codes, the autonomous
  systems, and the countries of ranges of addresses, shared and read-only for every token. The
  tests build a registry of
  their own, with writable, parent-bound, and shared types, a write-only field, and the hook, and
  run the isolation tests and the tests of the extensions over both registries. The node shows
  the health the hub link reports as its fields `connected`, `version`, `buffers`, and
  `metric-stores`. The special operations of
  [API-versioned-rest-management §23](adr/API-versioned-rest-management.md) (`special.rs`) are
  routed where the core holds the port `NodeCalls` (`Core::with_calls`), and the OpenAPI document
  describes them then: `GET /api/v1/measurements` and `GET /api/v1/graphs` read the series and
  the PNG image of the RRD file of a target's metric, which the type `metric-file` names, on the
  node that reported the file, by the tenant the hub recorded for the file, so a file of a
  deleted target stays its tenant's. Where the core reads the hub's own
  metric stores (`Core::with_own_files`), the two reads name a file by `target` or by `device`,
  the measured device of a file of those stores, and find there the files of the kind
  `own-metric-file` that the token's tenant reaches by the tenant their first write recorded, a
  target's among them after the target is deleted; such a file is read through `NodeCalls` as a
  call to the hub itself. `/api/v1/discovery-jobs` lists,
  starts, reads, and stops the discovery jobs of a node. Each takes the role check and reads the
  target, the node, the records, and the credential through the core's tenant check before it
  calls the node with the token as the origin, so a refused request calls no node; a node that is
  not linked answers 503, a refusal or a failure of the node 502, and no answer in time 504.
  The typed actions of `special/actions.rs` follow the same rules and replace the module's calls
  `rrd.*`, `metricStore.*`, and `snmp.*`: under `/api/v1/metric-files/{id}` the reads `state`
  and `summaries` and the actions `flush`, `forget`, and `delete`, a file of the hub's own store
  going to the hub; under `/api/v1/targets/{id}` the read `walk`, the read `scenarios/{scenario}`,
  and the action `polls`, each on the node that polls the target with the target's credential;
  `DELETE /api/v1/discovery-jobs/{node}/{job}`; and `GET /api/v1/nodes/{node}/scenarios`. An
  action that changes a node, and the reads of a file's state and summaries, which the module
  grants its global admin alone, take the role `admin`. A scenario the program does not have is
  refused before any call. The drop of a job checks only the node's tenant, so after a move of
  the node the new tenant can drop the jobs the old tenant started.
  The coverage table of today's module and the extract of its accesses lie in
  `imedge-contract-tests/coverage/`, with their test.
- **`imedge-hub`** — the composition crate of the hub and the program `imedge-hub`
  ([ARC-roles-and-protocol-crates §10](adr/ARC-roles-and-protocol-crates.md)). It reads a
  configuration of the role hub, `/etc/imedge-hub/hub.toml` by default, with `[hub] state_directory`
  and `admin_socket` defaulting to `/var/lib/imedge-hub` and `/run/imedge-hub/admin.sock`, and
  refuses the roles edge and all-in-one by naming the programs that run them. `composition::run`
  opens the central database, records the hub in it as a node, serves the admin socket, and then
  wires the service manager and the stop request of systemd to `run_node`, so it reports ready only
  with its store open. Built with the Cargo feature `mysql`, and with `[store] backend = "mysql"`
  and its `[store.mysql]` section, `mysql.rs` runs the hub in MySQL mode on the PHP hub's database
  through `imedge-adapter-php-mysql` instead
  ([DAT-mysql-mode-ends-with-rest](adr/DAT-mysql-mode-ends-with-rest.md)): with the admin
  socket and the hub link, whose change streams the ingest writes into the PHP hub's tables
  (`tests/mysql_streams.rs` against a MariaDB server of a test), and whose assignments come from
  the database through the adapter's `ConfigurationSource`; since Icinga Web 2 writes the database
  without telling the hub, a thread of `composition.rs` has the distribution compare each linked
  node's assignment with it every `compare_interval` seconds of `[store.mysql]`, 30 by default,
  1 to 86,400 (`tests/mysql_configuration.rs` with nodes of the test and two edge nodes as
  processes of the edge's program, which poll an snmpsim agent), but without the REST interface
  ([API-versioned-rest-management §26](adr/API-versioned-rest-management.md)), the receivers of
  the Icinga ingest, and the forwarding of traps, whose settings the configuration refuses there,
  as it refuses a
  `port` or `ca` its way to the server leaves unused; a hub whose name another node holds in the
  table of nodes refuses to start, and one that loses the lock to another hub stops by SIGTERM to
  itself and ends with the error; a hub built without the feature refuses the setting by naming
  it. `tests/mysql.rs` runs the hub as a process
  against a MariaDB server of a test. In MySQL mode `local_socket.rs` serves the compat RPC of
  `imedge-adapter-compat` with its `HubRouting`
  ([API-mysql-hub-serves-local-socket §4](adr/API-mysql-hub-serves-local-socket.md)): on the
  listener that systemd passes by `imedge-hub.socket` under the name `compat`
  (`passed_unix_listener` of the systemd adapter), or, where none is passed, on the path of
  `[hub] socket`, which the configuration refuses inside `/run/imedge` and in SQLite mode; with
  neither it serves none. The path lies inside `/run/imedge` as the kernel resolves it: with `.`
  and `..`, and with the symbolic links of its part that exists (`lies_in`). Before it serves the
  socket, passed or bound, the hub refuses to start where the socket's mode lets every user open
  it, where the edge's user `imedge` owns it, or where its group is one that user is in, and
  where that user may replace it: the socket's directory, unless sticky, is writable by every
  user, owned by `imedge`, or writable by a group of it (`owned_as_asked`, `directory_kept`,
  [API-mysql-hub-serves-local-socket §5](adr/API-mysql-hub-serves-local-socket.md)). The edge's
  user comes from the C library's user database through `nix` (`getpwnam`, `getgrouplist`); the
  static musl build of a release reads `/etc/passwd` and `/etc/group` alone, and the hub refuses
  to start where it cannot read them. A passed socket without a path, such as an abstract one, is
  refused, since no owner and mode guard it. The hub changes nothing of a passed socket, whose
  mode and owners are its unit's. The hub answers `node.*`
  itself, as a node of the role hub with no listener and no connection of the PHP mesh, and a
  call on its own metric store from the store of `[icinga]`, which a hub in MySQL mode opens
  without any receiver of performance data (`icinga::open_own_store`; `spool_directory`,
  `[icinga.api]`, and `[icinga.clickhouse]` are refused there), or from an empty set of stores
  without the section. It shows an edge node's change stream through the translation of
  `imedge-php-schema` (`HubEntries`). A hub in SQLite mode that systemd passes a socket serves
  no compat RPC on it
  ([API-mysql-hub-serves-local-socket §3](adr/API-mysql-hub-serves-local-socket.md)). systemd
  keeps the socket open whatever the hub closes, so the hub answers each client at once with one
  JSON-RPC error and ends the connection (`RefusingSocket`), and logs a warning at the start. Each
  client gets `REFUSAL_TAKES_AT_MOST` (1 s) in all, so that a slow one holds neither the next nor
  the stop, and an error of `accept` is logged and accepting starts again after
  `ACCEPT_BACKOFF` (1 s).
  `tests/local_socket.rs` runs the hub as a process on a MariaDB server of the test beside an edge
  node as a process of the edge's program: the contract suite against the hub's socket, a stored
  target that reaches its node within 5 seconds of the ship call, the socket systemd passes, the
  refused paths, a passed socket open to every user and one without a path, which the hub
  refuses, the refusal of each
  client of a passed socket in SQLite mode while the test keeps the socket open as systemd does,
  and the socket's group by `setpriv` through sudo, skipped where sudo asks.
  `imedge-hub backup <directory>` writes `inventory.db` there
  through the running hub's admin socket, or, where no hub answers, from the database under the
  hub's lock, and the
  token file `api-tokens` and the record `ca.fingerprint` of the CA beside it, and the CA's record
  `issued/` of the latest certificate of each node and the one it replaced, never a key, and
  prints the key id the copy's credentials need; `ca.rs` opens or creates the hub's CA before any
  listener, logs its fingerprint, issues or keeps the hub's own node certificate, and renews it on
  a thread of its own once two thirds of its validity have passed; the overview reads the
  certificates of the PHP mesh from `php-ca/signed/` of the state directory, which the switch of
  the hub fills; `imedge-hub ca fingerprint` prints the fingerprint of the CA,
  `imedge-hub ca sign --roles <roles> [<request>]` has the running hub issue a node certificate,
  `imedge-hub certificates` shows the overview, and `imedge-hub enrollment issue`, `list`, and
  `revoke` manage the enrollment tokens through the admin socket, `issue` printing the token once
  on its last line;
  `imedge-hub credential-key rotate` replaces the key of the credentials while no hub answers on
  the admin socket;
  `imedge-hub import <file>`, in the build with the feature `mysql`, imports the PHP hub's database
  that `[store.mysql]` of the file names into the hub's own store, before the hub's first start or
  after a first start that wrote nothing but the hub's own row (`import.rs`); it checks the store
  before it reads the source, and passes the hub's identity, so that a node of the hub's name under
  another UUID is refused; the build without it refuses, naming the feature. With
  `--php-store <uuid>`, in shadow operation, it leaves out the RRD files of the PHP hub's own
  metric store and reports their count, since the database does not tell that store from a
  node's; it refuses the hub's own store, `[icinga] store_uuid`, before it reads the source. With
  `--no-php-store` the PHP hub has no store of its own, and the import keeps every file. The
  command (`main.rs`) refuses, before it reads or writes anything, an import that names none of
  `--php-store`, `--no-php-store`, and `--ends-mysql-mode`, and `--no-php-store` beside either
  other. The switch calls the import itself with neither store option, since it names the PHP
  hub's store as the hub's own first. With
  `--ends-mysql-mode`, the import that ends the MySQL mode, it reads the configuration of the hub
  in MySQL mode as its source, refusing one without `[store] backend = "mysql"` or without the
  mark of the switch, which the switch in MySQL mode writes, and refusing `--php-store` beside
  it, and then writes the mark of the switch into the hub's configuration
  (SEC-tokens-name-node-until-switch §10); any other import writes none. `tests/import.rs` runs
  it against a MariaDB server of the test, during the ingest of a hub in MySQL mode, and the hub in
  SQLite mode on the result with edge nodes of two tenants, and on a database that a hub in MySQL
  mode wrote itself, whose edge node's stream the hub in SQLite mode then continues; its ignored
  test, run by hand once the
  PHP hub of `php-mesh.py` ingested a walk and stopped, compares that hub's database with its
  import through the repository ports;
  `imedge-hub compare <file>`, in the build with the feature `mysql` alone and refused as root
  (SEC-helper-sockets-guarded §10), compares in shadow
  operation the PHP hub's database that `[store.mysql]` of the file names with the hub's own
  store (`compare.rs` reads the configuration, wires the adapters, and writes the report; the
  comparison is the use case `compare.rs` of `imedge-app`): it opens both read-only beside the
  running hubs, the PHP hub's through
  `MysqlReader` of the MySQL adapter, which takes no lock and reads on one consistent snapshot of
  a read-only transaction at REPEATABLE READ, which it sets itself, and a SQLite store through
  `SqliteInventory::open_read_only`, read again until its positions stand still across the read,
  at most five times before the run fails, so that each side's positions belong to its rows. It
  holds them entity by entity through the inventory repository port, `every_nodes_records` where the
  store keeps no node of a record (MySQL mode), else `inventory_records` node by node (the SQLite
  store), translated by `imedge-php-schema` into the rows of the PHP hub's tables through the port
  `CentralSchema` (`SchemaRows` of the MySQL adapter), exactly, without the tolerance of the series.
  While a node's two positions differ, it reads both sides again, a `MysqlReader` on a new snapshot
  (`renew`), for up to `--catch-up`, and takes that node's rows, those of the targets either hub
  assigns it and, in SQLite mode, of the devices of the records the store keeps as the node's, from
  the last read at which they agreed; in MySQL mode, whose central schema keeps no record's node, no
  rows are attributed that way. A node still behind then is a difference. It leaves out the hubs'
  own rows and the files of each hub's own metric store of Icinga performance data, the PHP hub's
  named by the required `--php-store`, since the database does not tell it from a node's; with
  `--rrd` a `--php-store` other than the `uuid` of that directory's
  `.icinga-metrics/metric-store.json` fails the run, and without it a wrong one is not detected and
  hides the rows of that store's files on both sides. It reports each difference by target, table,
  and column, a node's positions in both, the rows the import leaves out by its own rule
  (`MysqlReader::left_out`, the import's placement) as known differences, and the targets, discovery
  candidates, and credentials one hub holds otherwise apart, as configuration drift, a secret shown
  as `(secret)` alone. `--node` names the nodes compared and fails on one neither hub knows. With
  `--rrd`, the PHP hub's metric store, it also holds that store's RRD files of Icinga performance
  data against the hub's own over `--period` within a tolerance, by `rrdtool fetch` through
  `RrdFileReader` of the RRD adapter and `imedge_domain::series`: the PHP hub's files on disk, never
  through its rrdcached, the hub's own flushed through its rrdcached first, each pair up to the end
  of the period less `--settle-window`, which must exceed the PHP hub's rrdcached's `-w` plus `-z`
  plus the longest check interval; a pair of which one file stopped updating before that window is a
  difference. Each run writes a Markdown and a JSON report of its own into `reports/` of the state
  directory and fails on a difference of G-4, not on drift or a known difference.
  `tests/compare.rs` runs it on two hubs fed the same change stream, in MySQL mode on a copy and
  in SQLite mode on an import, and on planted differences of rows and series; `tests/shadow.rs`
  holds that a hub in shadow operation reads a copy of the spool and writes its own RRD files
  alone, and binds no socket but its admin socket in MySQL mode;
  `imedge-hub switch <file>`, in the build with the feature `mysql` alone, switches the PHP hub to
  the hub (`switch.rs` reads the configuration and the PHP hub's files into the plan, refusing
  where it cannot, implements the ports of the hub's files and of the table of instances, and
  wires them; the switch is the use case `switch.rs` of `imedge-app`): it reads the records of the
  table of instances through `recorded` of `lock.rs`, which takes no lock, refuses a fresh record
  of a Rust hub or two fresh records, stops the PHP hub and waits until its record is stopped or
  stale and none of the PHP node's listeners, those of its `node.json` and of `--php-listener`,
  accepts a connection, and where the stop fails starts the PHP hub again and refuses, so that
  nothing changed; in SQLite mode it then imports into a staging directory beside the store,
  which replaces the shadow hub's database once the shadow hub stopped, keeping the token file and
  `ca.fingerprint`; just before the hub takes over the PHP hub's database, by that swap or by the
  configuration of MySQL mode, it checks the record and the listeners once more and undoes the
  switch where the PHP hub runs again; it copies the PHP hub's CA certificate and signed
  certificates, never its key, into `php-ca/`, rewrites the hub's configuration line by line
  (`toml_lines.rs`), keeping the old one, and writes the mark of the switch, `[hub] switched`,
  into the new one in either mode, refusing at the start a configuration that holds it already
  ([SEC-tokens-name-node-until-switch §10](adr/SEC-tokens-name-node-until-switch.md)), and in
  MySQL mode writes the tmpfiles override of
  `/run/imedge`, the socket unit, and the edge's socket beside the hub. A step that fails after
  the shadow hub's stop is undone in reverse order, which starts the PHP hub and the shadow hub
  again and names what it undid, or what failed of the undo and `imedge-hub-rollback` as the way
  back. Each action on the host's services is systemd's by default, through the systemd adapter,
  or a command of its options run through `bash -c`; `tests/switch.rs` runs it with commands of
  the test that log their order, against a MariaDB of the test, and
  `packaging/imedge-hub-rollback.sh`, which undoes the files the switch wrote and starts the PHP
  hub, and gives back the metric store that `[icinga] metric_store` of the switched configuration
  names by default; `imedge-hub migrate-php`, in the same build, splits a PHP node of the role
  all-in-one into the hub's configuration in MySQL mode on the copy of the shadow operation, the
  file that names the PHP node's database for the switch, and the edge's, without the metric store
  of Icinga performance data, which the edge's program writes (`imedge import-php --beside-hub`)
  behind the port `EdgeProgram` of the systemd adapter, since the hub's crate does not depend on
  the edge's (`migrate_php.rs`); neither runs a process itself, which the structural test holds
  (ARC-roles-and-protocol-crates §15);
  `crates/imedge-contract-tests/switch-hub.py` follows the README's runbook *Switching the hub*
  against the PHP hub of `php-mesh.py`, with commands of its own in place of systemd; the README's
  *What the Dev Container proves* says what it covers, and that no test applies `systemd-tmpfiles`
  as at a reboot;
  `imedge-hub stream <node> [--clear]` shows, and clears, the error that stopped a node's change
  stream through the admin socket alone, `imedge-hub tenant` and `imedge-hub token` manage
  tenants and API tokens there, `imedge-hub lifecycle` and `imedge-hub environment` the shared
  lifecycles and environments, and `imedge-hub node move` the tenant of a node; the admin socket
  holds the hub's point of the distribution. The hub opens its token file at the start and, where
  `[rest]` names a `listen` address, serves `imedge-adapter-rest` with the hub's registry over the
  store and the token file, on a thread and a runtime of its own; `tests/rest.rs` and
  `tests/credentials.rs` run it as a process. Its point of the distribution is `Distribution` over
  the store as its `ConfigurationSource`, which the REST interface passes and the hub link
  subscribes to; `tests/distribution.rs` runs it as a process against nodes of the test and the
  edge's adapter. The REST interface reaches the edge nodes through the `Links` of the hub link,
  which it holds as its `NodeCalls`, and shows their health through `WithHealth` over the store;
  `tests/calls.rs` runs it as a process against the edge's adapter with a metric store on
  rrdcached and rrdtool. Where `[icinga]` is set, `icinga.rs` opens the hub's own metric store of
  Icinga performance data, `metrics/icinga` of the state directory by default under a UUID
  derived from the hub's, with a bound of files (`files_at_most`, 100,000 by default), and starts
  the spool receiver on `spool_directory` and, where `[icinga.api]` names the API's `url`, `user`,
  `password_file`, and `ca`, the receiver of its event stream, each on a thread of its own; the
  password file must be the hub's user's as the REST key must be, and unlike the REST key it must
  be a regular file of at most 64 KiB, opened without following a link. An installation is
  expected to give the hub one source of a check's performance data, the spool or the event
  stream: with both, each check result arrives twice, the RRD file refuses the second as not
  newer and counts it as rejected, and a file the stream creates first carries no check command
  in its tags, since the stream's events name none. Where `[icinga.clickhouse]` names a `url`, a
  `user`, and a `password_file`, with `database`, `table`, `ca`, `batch_rows`, and `queue_batches`
  optional, the ingest exports the values the store took to ClickHouse on a thread of its own, so a
  check result that arrives twice reaches ClickHouse once; the password file
  must be the hub's user's and of mode 0600 or 0400, and the configuration refuses plain HTTP
  beyond the loopback. Without the section, the hub opens no connection to ClickHouse;
  `tests/clickhouse.rs` runs the hub as a process against a test double of ClickHouse, and
  `tests/clickhouse_server.rs` against the program `clickhouse`, ignored everywhere, CI included,
  since neither has it. The REST interface then reads
  that store through `WithOwnStores`, which answers a call on a metric store that names the hub
  from the store and passes every other call to the `Links`; `tests/icinga.rs` runs it as a
  process with a spool and a peer on the hub link.
  Where `[rest]` names a `certificate` and a `key`, the interface speaks HTTPS on rustls with
  `ring` through `tokio-rustls`, each handshake in a task of its own within ten seconds; without
  them it speaks plain HTTP, and the configuration refuses a `listen` address beyond the loopback
  then ([SEC-rest-tls-and-tenant-tokens](adr/SEC-rest-tls-and-tenant-tokens.md)). The hub refuses a
  key that others may access, and one its group may read unless root or the hub's user, the owner of
  the state directory, owns it.
  Where
  `[hub-link]` names a `listen` address, `hub_link.rs` binds it before the hub reports ready and
  serves `imedge-adapter-node-link` on a runtime of its own, presenting the hub's own node
  certificate and trusting the hub's CA alone, under the strict identity policy; the section names
  no file and takes no transition mode. On the same listener it serves the enrollment with the
  hub's CA and the token file through the use case `Enrollment` of the application crate, and
  the renewal over the hub link through the use case `Renewal`, which issues the request's key
  with the node UUID and the roles of the link's certificate and refuses another UUID or a
  certificate without the role peer. It renews only the certificate the CA recorded last for the
  node; the one the latest replaced, with a request of the latest one's key, receives the latest
  certificate again, and any other is refused, for good on a link that has not renewed
  (`HubCertificates::standing`, the files `issued/<uuid>.pem` and `issued/<uuid>.previous.pem`,
  which `HubCa` writes under an exclusive lock of `issued/`, so that the hub's writers, the verb
  `ca-sign` of the admin socket among them, record one after the other; `standing` and the
  backup read under the shared lock). A repeat of an enrollment records the
  node's certificate as its latest again (`HubCertificates::record_latest`). `Enrollment`
  serializes the enrollments, so that a token is used once, and checks the token, the request,
  and the node: a token naming a node fits that node alone, a known node enrolls only with a
  token naming it, and the tenant and the name must fit the inventory; a used token serves a
  repeat of its key and node alone. The token is checked before the request is read. A thread
  deletes the expired rows of the token file each minute. `tests/enrollment.rs` runs the hub as a
  process against nodes of the test, and against the edge's program `imedge`, which the tests
  build once per test process by `cargo build -p imedge-node` and take where cargo names its
  executable, so that cargo decides whether the program is fresh (`common::edge_program`);
  `tests/renewal.rs` runs the renewal so against `imedge` and peers of the test.
  It starts the `Ingest` of the change streams
  over the
  store, and the `TrapForwarding` of the trap streams over the store, which sends the traps to the
  Icinga API where `[icinga.api]` is set (`icinga::trap_events`) and only keeps them without it;
  `tests/traps.rs` runs the hub as a process against the edge's adapter and a test double of the
  Icinga API. `tests/hub_link.rs`
  runs the hub as a process against the edge's adapter and peers of the test, and
  `tests/change_streams.rs` against the edge's adapter over a state store that the polls of a
  recorded walk filled. It shares the domain, the application crate, the PKI adapter, and the
  systemd adapter with the edge, and depends neither on `imedge-node` nor on an adapter only the
  edge wires, which the build script's gate holds.
- **`packaging/`** — the installation `install.sh` and the files it puts in place beside the
  static binaries `/usr/bin/imedge` and `/usr/bin/imedge-shadow-compare`: the unit of the service
  `imedge` of type notify, which grants no capability and sets `NoNewPrivileges=yes`,
  `ProtectSystem=full`, and `PrivateTmp=yes`, the tmpfiles entry of the socket directory
  `/run/imedge`, and the rollback script `/usr/sbin/imedge-rollback-php`. No package carries
  them; the README's *Installing the node* runs `install.sh`, which refuses a host of the PHP
  node's package without `--hub`, installs rrdtool by dnf, apt, or zypper and the unit and the
  tmpfiles entry at the paths of the PHP node's package under `/usr/lib` on every named
  distribution, and the comparison and the rollback on the dnf family alone, and the repository's
  `LICENSE` and `THIRD-PARTY-NOTICES.md` in `/usr/share/doc/imedge` on every one, and from a
  release archive its `licenses/` in `/usr/share/doc/imedge/node`, or `hub` with `--hub`. Where
  `net.ipv4.ping_group_range` leaves the group `imedge` out, it writes and applies
  `/etc/sysctl.d/60-imedge-ping.conf`, which widens the range to the group, so the ICMP collector
  opens its unprivileged socket. Beside `imedge.conf` it installs
  `/usr/lib/tmpfiles.d/imedge-edge.conf`, which creates `/run/imedge-edge` with mode 0750 for the
  edge node beside a hub, in a file of its own
  ([API-mysql-hub-serves-local-socket §6](adr/API-mysql-hub-serves-local-socket.md)). With
  `--web-user <user>`, on a hub host, it creates the group `imedge-web` and makes the web server's
  user its only member, refusing the user `imedge`, an unknown user, and a group that holds
  another member already
  ([API-mysql-hub-serves-local-socket §5](adr/API-mysql-hub-serves-local-socket.md)); it leaves
  the restart of the web server to the operator. With `--hub` it installs the hub alone, never a
  file of the edge
  ([OPS-node-and-hub-released-apart §5](adr/OPS-node-and-hub-released-apart.md)): the service
  user `imedge-hub` with its home `/var/lib/imedge-hub` (0700), `/etc/imedge-hub` (0750, root and
  the group `imedge-hub`), `/usr/bin/imedge-hub` of the archive it runs from, with or without the
  feature `mysql`, the units
  `imedge-hub.service` (type notify, user `imedge-hub`, `StateDirectory=imedge-hub`),
  `imedge-hub-compare.service` and its timer `imedge-hub-compare.timer` (`OnCalendar=daily`), which
  run `imedge-hub compare` on `/etc/imedge-hub/php.toml` with the PHP hub's metric store of
  `/etc/imedge-hub/compare.env`, and the tmpfiles entry
  `/usr/lib/tmpfiles.d/imedge-hub.conf` of `/run/imedge-hub` (0700). It enables none of them and
  ships no `imedge-hub.socket`, so a hub in shadow operation serves no `/run/imedge/node.sock`
  ([API-mysql-hub-serves-local-socket §4, §7](adr/API-mysql-hub-serves-local-socket.md)); the
  switch of the hub adds that unit. On the PHP hub's host, where the PHP node's package is
  installed, `--hub` says so in a note, and the PHP node's files stay as its package installed
  them; without `--hub` the script refuses that host. The switch and the hub's rollback run no
  file of the edge; `imedge-hub migrate-php` runs the edge's release binary there, by
  `--edge-program`. The operator's socket unit must
  take these values of `[Socket]`, which `scripts/check-install.sh` checks where the unit is
  installed, by `systemctl show` where systemd runs and else from the unit and its drop-ins, the
  last assignment winning, and the hub checks the mode and the owners of the socket and its
  directory at its start:

  ```ini
  [Socket]
  ListenStream=/run/imedge/node.sock
  FileDescriptorName=compat
  SocketUser=imedge-hub
  SocketGroup=imedge-web
  SocketMode=0660
  Service=imedge-hub.service
  ```
  `scripts/check-install.sh` runs it in a container of each distribution in CI, started by
  `scripts/check-build.sh`, whose `--install` the variable `CHECK_BUILD_CI` turns on there.
- **Releases** — [`packaging/release.sh`](../packaging/release.sh) builds the archives of a tag,
  and [`.github/workflows/release.yml`](../.github/workflows/release.yml) runs it on the push of
  the tag and drafts the release on GitHub
  ([OPS-node-and-hub-released-apart](adr/OPS-node-and-hub-released-apart.md)). The edge node and
  the hub have versions of their own, in `crates/imedge-node/Cargo.toml` and
  `crates/imedge-hub/Cargo.toml`; the tag `node-v<version>` packs `imedge` and
  `imedge-shadow-compare`, the tag `hub-v<version>` the hub without and with the feature `mysql`,
  each archive per musl target with `packaging/`, the licence, `licenses/` with the licence texts
  of the linked crates from [`packaging/notices.py`](../packaging/notices.py), the toolchain's
  notices of the Rust library, and the licences of musl and libunwind from `packaging/licenses/`,
  and a `VERSION` that names the hub link versions and the base of the roles extension.
  `scripts/test-release.sh` is its self-test.
- **Build script** — [`scripts/check-build.sh`](../scripts/check-build.sh) runs the commands of
  [OPS-cargo-tests-name-all-failures](adr/OPS-cargo-tests-name-all-failures.md) and the gates of
  [SEC-no-system-libraries](adr/SEC-no-system-libraries.md): cargo deny with its bans, only `ring`
  and `libsqlite3-sys` on `cc`, SQLite only from the bundled source and with no feature that loads
  extensions, nor `LIBSQLITE3_SYS_USE_PKG_CONFIG`, and the musl release binaries of x86_64 and
  aarch64 without a shared library, each binary of a release (`imedge`, `imedge-hub`, and
  `imedge-shadow-compare`). Its first step fails where the C headers of musl for aarch64 are
  missing, naming `musl-dev:arm64`; clang compiles SQLite for aarch64 against them and its own
  headers alone
  ([OPS-devcontainer-carries-arm64-musl-headers](adr/OPS-devcontainer-carries-arm64-musl-headers.md)).
  A gate on `cargo tree` fails where
  `imedge-node` or `imedge-hub` depends on the other, or on an adapter only the other role wires:
  for the hub, the collectors, the state store, the PHP-hub adapter, and the hub-link adapter of
  the edge, and for the edge, the SQLite, admin, and node-link adapters of the hub
  ([ARC-roles-and-protocol-crates](adr/ARC-roles-and-protocol-crates.md)). Every step runs with
  `PROTOC` set to a file that does not exist, so that no build calls `protoc`
  ([OPS-one-crate-per-port §13](adr/OPS-one-crate-per-port.md)). Every test runs once in
  the step *Tests*. The step *Tests of each role* then builds each composition crate alone, with
  the features of its own build: `imedge-node` with its defaults, without any feature, linted too,
  so that the feature `php-hub` stays one the node can leave out, and with the feature `bench`, and
  `imedge-hub` with its defaults and with the feature `mysql`. Each build runs only the tests its
  features change: the unit tests, the integration tests whose code, comments, or strings name
  the feature, and a short named list, as `role_tests` says; its self-test holds the lists to the
  table `scripts/fixtures/check-build-roles.txt`. Before the builds of `imedge-hub`, the step
  builds `imedge-node` with its defaults (`cargo build -p imedge-node`), so that a failed build of
  the edge shows on a line of its own; the hub's tests run that build themselves and take the
  program cargo names. Every build of the edge links its program to `target/debug/imedge`, so the
  steps of one run may run different programs from that place. The crates `imedge-app` and
  `imedge-domain` and the adapters compat, icinga, php-hub, php-mysql, pki, rrd, snmp, sqlite, and
  store each have a feature `testing` that brings items for tests alone. A gate of it only adds an
  item and changes no item the program runs, so the program behaves alike with the feature and
  without it. A gate on `cargo tree` fails where a release build turns such a feature on. Another
  fails where `imedge-hub` without its feature `mysql` reaches a MySQL client,
  `imedge-adapter-php-mysql`, or `imedge-php-schema`. The static release builds the hub with the
  feature `mysql` too, under `mysql/` of the target directory
  ([DAT-mysql-mode-ends-with-rest §1, §2](adr/DAT-mysql-mode-ends-with-rest.md)). CI builds the
  static release binaries on every run, by the variable `CHECK_BUILD_CI`. A local run builds them
  only when a file they depend on, a function or setting of the script the step runs, or an
  exported variable a build reads changed since the step last passed in the same target directory,
  and says on a line ending in `[build/release:skipped]` when it skips them; an edit elsewhere in
  the script keeps its stamp.
  Every `cargo test` of the script runs with `--no-fail-fast`, so that a red run names every
  failing test. Each step's output, stderr included, goes through `tee`; a step that fails leaves
  it whole in `.scratch/check-build-failure.log`, which the last line names with the key
  `[build/step:failed]`, and a run that passes leaves the log of an earlier failure as it is.
  A test that needs a tool and finds it missing prints "<tool> is not installed: this test checks
  nothing", or names two or three tools as "<tool> or <tool>" and "<tool>, <tool>, or <tool>",
  and passes outside CI. The steps Tests and Tests of each role run libtest with `--show-output`
  and keep that output in `.scratch/check-build-tests.log`, not on the terminal. A notice whose
  tools all lie on the `PATH` or under `/usr/sbin` or `/sbin` fails the step on a line ending in
  `[build/tests:unchecked]`; every other line that ends in "this test checks nothing" is reported
  on a line ending in `[build/tests:nothing]`.
- **Outside consumer** —
  [`scripts/check-outside-consumer.sh`](../scripts/check-outside-consumer.sh) writes a workspace
  in a temporary directory that depends on the three protocol crates by a git dependency on this
  clone at `HEAD`, by the one dependency entry of `proto-snmp`'s `README.md` and with no patch
  entry, builds it offline from Cargo's cache, and runs the tests of `proto-icmp` and
  `proto-snmp` there, the test of the padding among them, on async-snmp from crates.io. Cargo
  cannot test a dependency whose dev-dependencies the consumer's workspace does not resolve, so
  `proto-tcp` (dev-dependency `socket2`) is only built
  ([OPS-async-snmp-from-its-release](adr/OPS-async-snmp-from-its-release.md), G-13). It needs
  no crate that the workspace's build lacks, so `nuc gate` runs it and its self-test, each by its
  `[[check]]` table in `nuc.toml`
  ([OPS-uncached-crate-check-runs-offline §3](adr/OPS-uncached-crate-check-runs-offline.md));
  CI fetches the workspace's crates before `nuc gate` runs.
- **Repeated messages** — [`scripts/check-repeats.sh`](../scripts/check-repeats.sh) fails on a
  commit of a branch whose subject and body equal those of an earlier commit of it, as a retry that
  reuses the message file of the commit before it does. It names the later commit and the earlier
  one. It reads no merge and no fixup, a commit whose subject starts with `fixup!`, `squash!`, or
  `amend!`. It reads the branch above its merge base with `origin/main`, else `main`, in CI's
  checkout of a pull request too, where that range holds the commits of the pull request. Its
  cases stand in `scripts/fixtures/check-repeats.txt`.
- **Mutation testing** — [`scripts/sensor-mutants.sh`](../scripts/sensor-mutants.sh) runs
  cargo-mutants on the functions a range of commits changed and lists the mutants the tests did
  not catch; it reports and never fails. `.github/workflows/mutants.yml` runs it weekly on the past
  week's commits on `main`, split over jobs by `--shard`; started by hand, it can mutate the whole
  workspace instead
  ([OPS-cargo-tests-name-all-failures §12](adr/OPS-cargo-tests-name-all-failures.md)). Neither
  `nuc gate` nor `checks.yml` runs it.
- **Baseline benchmark** — `bench/` with
  [`scripts/bench-baseline.sh`](../scripts/bench-baseline.sh): it runs the PHP node at the
  commits of `bench/php-node.json`, MariaDB, and snmpsim as processes in the Dev Container
  ([OPS-devcontainer-carries-arm64-musl-headers](adr/OPS-devcontainer-carries-arm64-musl-headers.md)),
  raises the targets until saturation, and reports every figure of Q-1 with the resource that
  limited it. A warm-up lets the node create its RRD files before a step measures them, and a
  bisection narrows each capacity. It runs on instruction, as a check that no `[[check]]` table
  declares
  ([OPS-baseline-benchmark-on-instruction](adr/OPS-baseline-benchmark-on-instruction.md)); its
  self-test runs in `nuc gate`.
  One command makes two runs back to back on one boot of the host and compares them.
  `baseline.py` drives the run, `analysis.py` derives and compares the figures and is the part the
  self-test decides, `phpnode.py` speaks to the PHP node's control socket and Redis, and
  `sampledata.py` writes the synthetic device the simulator serves while no recorded walk exists.
  With `--node rust` it drives the Rust node of `--rust-binary`, built with the feature `bench`,
  under the same simulators, targets, scenarios, ramp, and figures: a new set of targets rewrites
  its `[bench]` and restarts it, its stats line in the log stands in for the PHP node's Redis
  (polls, drops, the queue), and it measures no discovery, ingest, scenario latency, or
  end-to-end latency, which the Rust node does not offer yet. Its report lists the figures it
  measures, as a report of the hub or of `--only ingest` does. A comparison, `--compare` and that of
  the runs of a series included, judges only the figures both reports measured. The report names the
  commit of the binary by `--rust-commit`, or names it unknown; the checkout the harness ran in
  stands apart. `--compare-build <report>` holds the last run against a report of another build,
  apart from criterion 2. It judges each figure only in the direction that is worse: worse beyond 10
  percent fails, and better is reported and never fails. Reports of two kinds of node, or that
  measured other figures, decide neither comparison. The option takes the Rust node alone, while
  `baseline.py compare-build <base> <new>` takes two reports of any one node.
  `baseline.py versus <php> <rust>` sets a PHP run and a Rust run of one quiet window side by side
  and decides the figures a ticket holds the Rust node to; so far stored measurements per second.
  With `--node hub` it drives the
  Rust hub of `--hub-binary` in SQLite mode as it ships, its writing connection's settings read
  from the hub's log and recorded with the figure: the backlog of `measure_ingest`, the health of
  1,000 synthetic targets, reaches the hub as the change stream of one node over the hub link,
  and the figure counts from the hub's first read to its read from the last change, which it
  sends only once that change committed; then 100 nodes push 1,000 changes per second for ten
  minutes, and `analysis.hub_scale` decides Q-6 from their lag (at most 10 s) and drain (to 2 s
  within 60 s). The nodes are the change sources of `imedge-hub-load`, with certificates the
  harness issues with openssl, and `imedge-hub stream` confirms each node's position. `--only
  ingest` measures the PHP node's ingest alone, so that `versus` sets it beside the hub's in one
  window and decides changes per second in the central database. `bench/icingaweb2.sh` stands up
  Icinga Web 2 with the IMEdge module in the Dev Container beside the PHP hub of `php-mesh.py`,
  with third-party code under `.scratch/` only, for the manual checks of the runbook's step 3.
  It measures at the boundaries the Rust node shares (rrdcached, the central database, the
  simulator, the processes) except for the scenario durations, which only the PHP node's Redis
  holds. Two rules of the comparison, by the maintainer's decision of 2026-11-21, apply equally
  to the later measurement of the Rust node:
  - End-to-end latency (p50 and p99) is informative. It is reported and compared with a note on
    its spread, but it is not held to the 10 percent rule of two runs. The harness takes it from
    300 probe samples in whole milliseconds at 1,000 targets, and its p99 spread from 86 to
    170 ms across runs.
  - Retest rule: the first failed load of a capacity search is measured a second time, and it
    fails only if both measurements failed. This biases a capacity upward, by up to one bisection
    step, at most about 3 percent once the bracket is narrow. The same rule on both nodes cancels
    the bias.
- **Compose lab** — `lab/` holds a compose stack of the classic PHP IMEdge to try on a
  workstation with Podman or Docker, outside the Dev Container: a PHP hub, a PHP edge node joined
  to it by a peer link, Icinga Web 2 with the IMEdge module, MariaDB, and a simulated SNMP switch.
  It takes the PHP repositories at the commits of `bench/php-node.json` and the Icinga Web 2
  releases of `bench/icingaweb2.sh`. It is no part of the product, and no check or CI job builds
  its images ([`lab/README.md`](../lab/README.md)).
- **`imedge-hub-load`** — the change sources of the hub's benchmark: a library and the program
  `imedge-hub-load`, a tool apart from the hexagon like `imedge-contract-tests`, on `imedge-link`
  and `imedge-domain` and no adapter. Each source plays an edge node over the hub link with a
  certificate of the run's CA and answers the hub's reads of its change stream from memory;
  `backlog` times a backlog through the hub, and `load` samples each node's lag under a rate.
  `crates/imedge-hub/tests/load.rs` links them to the hub's program.
- **`imedge-contract-tests`** — the compatibility contract of the local socket as a suite that runs
  against any socket ([API-icinga-via-compat-adapter](adr/API-icinga-via-compat-adapter.md)).
  `cases/methods.json` lists the 35 methods Icinga Web 2 calls, four of them composed at run time,
  with their call sites, and `node.streamDbChanges` for its stream positions. `cases/<method>.json`
  holds the contract cases. A case compares the response exactly except where it names a place by a
  JSON pointer and a kind (`src/matcher.rs`), and variables stand for what belongs to the node under
  test. Stream positions bound the entries an answer may hold, and an error message is pinned up to
  what changes by nature. Where the node sends upstream content, such as the scenario definitions,
  the case holds a structure written by hand instead of a recording. Where the maintainer chose a
  deviation (Q-5), because the PHP node answers with an upstream defect or because its answer
  would end a peer link, the case holds the correct answer and a `deviation` with why, the PHP
  node's response, and its own `vary`; a recording keeps both. Where no recording can hold the PHP
  node's response, the why says so and cites the PHP code it is written from. A run against the
  PHP node (`--php`) checks such a case against the PHP node's response, outcome, and rules, and
  reports it as deviating. The PHP node's positive
  error codes are no such defect while PHP code reads the answers; a test pins them. The case of
  `snmp.scenario` past the bound of an answer needs the variable `largeDeviceAddress`, a target
  whose interface table takes the answer past 16 MiB. The compat adapter's tests give it; the
  fixtures of the scripts below hold no such agent.
  The program `imedge-contract`
  runs the suite (`run`) or records the answers of a node (`record`); with `--targeted` it sends
  only the cases that name a target, to a socket that passes them on, such as a hub's. It skips a
  case that names a fixture variable the run does not set, one no `--var` gives and no case
  captures, and names it as `skip` on a line of its own with the variable below. A skip fails no
  run, so a hand run of the scripts below reports the case of the bound as not decided.
  `rust-hub.py` holds the skips it expects, as it holds the hub's deviations, and fails its
  verdict on any other. The program refuses a `--var` that no case of the whole suite names,
  before any request, so that a misspelt name fails rather than skips. The
  suite's tests run without the skip, so a case there fails on a variable they leave unset, and a
  test holds that their fixture sets every variable a case names.
  `rust-node.py --mesh` joins the Rust node to the PHP hub of `php-mesh.py` for that run.
  `rust-hub.py` runs the Rust hub in MySQL mode on a MariaDB of its own beside a Rust edge node
  on the hub link, runs the whole suite against the hub's socket, walks, scenarios, and discovery
  included, and with `--web` drives Icinga Web 2 of `bench/icingaweb2.sh` on that socket over
  HTTP: the views, the form that stores and deletes a target, a graph of the edge node, and the
  module's discovery command.
  `php-node.py` starts a PHP node in the contract fixture with the services of the baseline
  benchmark, and prints the variables the suite needs. The suite's own tests replay the recorded
  responses on a socket of their own, so CI runs them without a node; the run against a node is an
  ignored test. A crate apart from the hexagon: no crate depends on it but in its tests, and it on
  none of the workspace. Its client keeps a netstring framing of its own rather than
  `imedge-wire`'s, so that it stays an independent oracle of the node's framing.
  - `cases/peer-link.json` holds the messages of a peer link between a PHP hub and a PHP edge
    node: the routing message each side sends first, then the hub's calls to the node in their
    order, with the forms of the credentials and targets it sends. `php-mesh.py` starts that hub
    with MariaDB and that edge node, joins them through a relay that ends TLS on both sides and
    logs each message, and records the file (`--record`). It also opens a tunnel through which a
    plain TCP client talks to the PHP hub over TLS as a peer, and prints what a Rust node needs
    to reach the hub's listener with TLS of its own.
  - `cases/peer-link-refused-credential.json` holds the hub's credentials with one the node cannot
    use: the correct exchange, in which the node answers `true` and the hub sends the targets, and
    as its deviation the PHP node's two exchanges, written by hand. Holding a target of that
    credential, the PHP node fails `snmp.setCredentials`, and the hub sends no targets. Holding
    none, as after a start, it takes the credentials and fails `snmp.setKnownTargets`.
- **Walk capture** — `tools/walks/walks.py` captures the SNMP walks of a device, the default
  context and each SNMP context its profile's context scenarios name, and anonymises them into
  snmprec files by the list of `tools/walks/checklist.toml`; raw walks stay under `.scratch/`.
  `tools/walks/lab.sh` runs two net-snmp agents with FRR's bgpd in the Dev Container, and
  `crates/imedge-domain/tests/captured.rs` replays their anonymised captures. The README says how
  a maintainer captures and reviews a walk.
- **Wire protocol description** —
  [`schema/php-hub/mesh-protocol.md`](../schema/php-hub/mesh-protocol.md) describes the protocol
  of the PHP nodes: the framing, the JSON-RPC forms, the connection set-up, the routing messages,
  the peer types, the hub's calls to a node, and the change stream answer. What lasts from it:
  - Both sides of a new peer link first send `node.getDirectlyConnectedNodes`; then the hub calls
    `node.getName`, `node.getAvailableMethods`, `snmp.setCredentials`, `snmp.setKnownTargets`,
    and, every 2 seconds while nothing is new, `node.streamDbChanges`.
  - The hub skips a node whose name contains `/`, and refuses to register two nodes of one name.
  - The PHP nodes compute a peer type but no call depends on it.
  - The hub's CA is RSA with SHA-256 signatures and puts the node's UUID into a DNS name; the
    hub negotiates TLS 1.3, which rustls with `ring` accepts with its standard verifier.
  - The hub's listener runs each new peer's handshake and waits for its routing answer before it
    accepts the next peer, without a timeout; a peer that closes before answering ends the
    listener.
- **Golden files** — `bench/golden.py` runs the PHP node with the harness of the baseline on
  each recorded walk and writes the golden files of the SNMP scenarios for one target: the
  measurements under `crates/imedge-domain/tests/golden/` and the change stream entries under
  `crates/imedge-php-schema/tests/golden/`; with `--sequence` it polls walks in turn with an
  outage of the target before the last, and `crates/imedge-node/tests/golden_stream.rs` holds the
  creates, updates, and deletes of the state store read through the PHP-hub adapter to them.
  `crates/imedge-contract-tests/hub-rows.py` has the PHP hub of `php-mesh.py` read a Rust and a
  PHP edge node that poll one walk and compares the rows in its database, those of their RRD
  files included, and requests a graph of a Rust node's file through the hub; with `--hubs` it
  compares the rows the PHP hub and a Rust hub in MySQL mode write for one Rust node, and with
  `--web` it requests the views of Icinga Web 2 on the Rust hub's database.
  `bench/rrd_definitions_golden.php` runs the PHP node's classes and rrdtool on a few
  measurements and records the UUIDs of their archive sets and data source lists under
  `crates/imedge-php-schema/tests/golden/`. `bench/rrd_golden.py`
  hands a fixed sequence of
  measurements to the PHP node's metric store through its Lua script and writes what
  `rrdtool info` and `rrdtool fetch` read from each file under
  `crates/imedge-adapter-rrd/tests/golden/`. The PHP node loses the first measurement of an
  instance whose file it creates; the Rust store writes it. `bench/icinga_golden.py` gives the PHP
  metrics feature's receiver `PerfDataSpool` a fixed set of spool files and records the files it
  wrote, with the instance and subject of each, under `crates/imedge-adapter-icinga/tests/golden/`.
- **Metrics feature description** —
  [`schema/php-hub/metrics-feature.md`](../schema/php-hub/metrics-feature.md) describes how the
  PHP metrics feature reads the performance data spool of Icinga 2 and the performance data, and
  how it names files and data sources; its event stream receiver is unused at the analysed
  commit. It names where the Rust hub deviates.
- **Central schema description** —
  [`schema/php-hub/central-schema.md`](../schema/php-hub/central-schema.md) describes the MySQL
  schema of the PHP hub at the analysed commit of `inventory-feature`: its 39 tables with every
  column, type, and origin, its 15 migrations, and what the hub's migration runner and its ingest
  of change streams do with them. It is the interface of step 1 and the source
  of the import of step 2
  ([API-mixed-operation-compatible](adr/API-mixed-operation-compatible.md),
  [DAT-central-store-own-schema](adr/DAT-central-store-own-schema.md),
  [DAT-mysql-mode-ends-with-rest](adr/DAT-mysql-mode-ends-with-rest.md)). What lasts from it:
  - The PHP hub writes only the twelve tables and their columns that its section *Change stream
    entries* names: six from the nine scenarios the PHP scheduler runs, the target health, and
    five of RRD files. The PHP-hub adapter translates records into those rows
    ([ARC-php-schema-in-shared-crate](adr/ARC-php-schema-in-shared-crate.md)). The PHP hub stops a
    node's whole change stream on an entry it cannot write, such as one for a table the schema
    lacks, until an operator clears `datanode.db_stream_error`; it skips a create of an existing
    row.
  - The sixteen other scenarios of `snmp-feature` do not run there, and fourteen of them name
    tables the schema lacks. The PHP-hub adapter withholds from a PHP hub every record whose
    destination table or columns the schema lacks, since one such entry stops the node's change
    stream; its translation holds no table for them.
  - A database of the analysed commit records version 14 or 15 with the same tables, and
    `inventory_rack.tenant_uuid` exists only where the full schema created the database. The
    import and the MySQL mode must accept both.
  [`scripts/check-php-hub-schema.sh`](../scripts/check-php-hub-schema.sh) holds the description to
  itself in every run of the checks, and compares it with clones of `inventory-feature` and
  `snmp-feature` given by `--inventory` and `--snmp`.
- **Golden path** — the run of the node through every layer: the use case `run_node` in
  `crates/imedge-app/src/run.rs` calls its ports, `crates/imedge-adapter-systemd` implements them,
  and `composition::run` in `crates/imedge-node/src/composition.rs` wires them; `main.rs` only
  parses the command line and calls it. The hub runs the same use case, wired in
  `crates/imedge-hub/src/composition.rs`. Its test pattern: the use case is tested with
  fakes of its ports beside its code, the adapter against a real socket beside its code, and the
  program as a process in `crates/imedge-node/tests/service.rs` and
  `crates/imedge-hub/tests/service.rs`. The structural test of the shape
  is `crates/imedge-node/tests/architecture.rs`; it reads `cargo metadata`, and the sources of
  both composition crates, which start no process outside their tests.

## Tenant of a file of Icinga performance data

The hub matches an Icinga host to a target by name: a host matches the target whose UUID its name
is, in the forms the PHP metrics feature reads as a UUID (`imedge_app::performance::host_uuid`),
as the PHP metrics feature makes such a name the subject of the host's files. A host of another
name matches no target. The subject of a host, the `device` of its files, is that UUID, or the
UUID of version 5 of its name in the PHP metrics feature's namespace.

The receivers record the tenant of a file at their first write to it, in `hub_metric_files`, and
keep it afterwards, when the target is deleted or the host's name changes
([API-versioned-rest-management §14](adr/API-versioned-rest-management.md)):

- a file of a host that matches a target belongs to that target's tenant;
- a file of a host whose name is no UUID never had a target, since every target is named by a
  UUID: it belongs to the default tenant, by the maintainer's decision of 2026-12-01;
- a file of a host whose name is a UUID that names no target may be one of a deleted target, which
  the hub cannot tell apart: it gets no tenant, and no token reaches it. This reading is stricter
  than the maintainer's decision of 2026-12-01 ("the default tenant for a host that matches
  none"), and fails closed; the maintainer accepts it or not at the pull request of `feat/hub`;
- a file the import of a PHP hub recorded with a tenant keeps it; one recorded without a tenant
  takes it at the receivers' first write by the same rules, which is how the hub shows that a
  file of the PHP hub never had a target: its subject is a version 5 UUID of a name that is no
  UUID.

Such a file without a tenant stays open: it has neither a recorded tenant nor a target. Once a
target of its host's UUID exists, such as one an operator creates or the import of a PHP hub
brings after the receivers' first write, the receivers' next write to the file records that
target and its tenant (`PerformanceFiles::claim`, on the file's device alone, the tenant read
from the target in the statement that records it); and the import may record a tenant for it
(`record_metric_file`), but never the default tenant for a file the receivers wrote. The
repository assigns the UUID of a target, so a target of that UUID is the host's own; a deleted
target's UUID does not come back, unless the import of a PHP hub re-creates a target of that
UUID: then the open files of that host go to that target's tenant.
The first write takes the tenant of a matched target the same way, in the statement that
records it, and records no tenant where the target is gone by then.

A deleted tenant's files become no one's for good: neither a later write nor the import gives
them a tenant again. The special operation of measurements reaches a file by its recorded tenant
alone.

## Traps sent to Icinga

The hub reads the trap stream of each edge node that follows it (ticket 13 of the hub,
[API-hub-link-protocol §8](adr/API-hub-link-protocol.md)) and, where
`[icinga.api]` is set, sends each trap to Icinga 2 as the result of a passive service, by the
maintainer's decision 37 of 2026-12-04:

- the action `process-check-result` of the API, for the service `SNMP Traps` of the host whose
  name is the trap's target UUID in lower case with hyphens, the name the performance data of
  the target's checks matches by;
- the state WARNING, whatever the trap; the hub applies no rule per trap type or MIB;
- the output: a first line with the SNMP version, the kind, the trap OID, the source address,
  and the time the node received the trap in UTC; a line per variable binding, its OID, type, and
  value; a line where the node cut the trap; and as the last line `Trap <node UUID>/<ms>-<seq>`,
  the trap's identifier, the node and the trap's position in that node's trap stream;
- the check source: the node UUID.

Each text of the trap in the output, the trap OID and each binding's OID, type, and value, is
escaped, so that no trap adds a line and no trap puts markup into the output. The hub writes each
of these characters as `\xNN`, its code point in two lower-case hexadecimal digits, or as
`\uNNNN` above `\xff`:

- every control character, CR, LF, and tab included;
- the separators of lines and paragraphs, U+2028 and U+2029;
- the format characters of bidirectional text, Unicode's `Bidi_Control`: U+061C, U+200E, U+200F,
  U+202A to U+202E, and U+2066 to U+2069, so that no trap reorders how a line of the event reads;
- `<`, `>`, and `&`, so that no tag or entity reaches Icinga Web 2, which renders HTML in the
  output;
- the backslash itself, so that the escaping stays unambiguous and no `\n` of a trap reaches a
  view that renders it as a line break.

A value with a line break, such as an octet string the receiver keeps as text, therefore stays on
its own line, and the identifier stays the only `Trap` line and the last one.

The identifier stands in the output and not in a field of its own: the action takes no field for
it but `check_source`, which names the node alone, and `performance_data`, which would make it a
measurement. The output is what Icinga 2 keeps with the state history and passes to notifications
and to the IDO and Icinga DB, so the operator reads the identifier wherever the event appears, and
a receiver that must drop an event sent twice finds it on the last line. The node UUID stands in
`check_source` as well, so that Icinga Web names the node as the source of the result.

What the API answers decides what becomes of a trap:

| Answer | The trap |
| --- | --- |
| 2xx, each result with code 200 | taken |
| 404: the host or its service `SNMP Traps` does not exist | refused for good |
| any other 4xx but 401, 403, 408, and 429 | refused for good |
| results whose codes are all 4xx at any status, as where passive checks are off | refused |
| 401, 403, 408, 429, other 5xx, no answer within 30 seconds | tried again later |

A trap refused for good would be refused again, so the hub logs the refusal with the API's answer
and counts it per answer of the stream, and moves on: it stays in the hub's store, listed over
REST, and does not hold up the traps after it. A trap the API could not be asked about is tried
again after one second, doubled up to 30 seconds, as long as it takes, and the hub reads no
further trap of that node meanwhile; the node keeps them within its bounds. The hub creates
nothing in the configuration of Icinga 2: the operator defines the passive service on each host
that is to show traps, as the README's apply rule does.

The delivery is at least once: the hub records the position of an answer only once every trap of
it went through, so a hub stopped in between sends those traps again with the same identifier,
and its store, which keeps a trap once by node and position, holds each once.

## The table of the ClickHouse export

The operator creates the table of the export before setting `[icinga.clickhouse]`; the hub issues
no DDL
([DAT-icinga-measurements-optionally-to-clickhouse §8](adr/DAT-icinga-measurements-optionally-to-clickhouse.md)).
The reference DDL, with the default names of the hub's configuration:

```sql
CREATE TABLE imedge.measurements
(
    time DateTime64(3, 'UTC'),
    hub UUID,
    host String,
    service String,
    metric String,
    value Float64,
    unit LowCardinality(String)
)
ENGINE = MergeTree
PARTITION BY toYYYYMM(time)
ORDER BY (host, service, metric, time)
SETTINGS non_replicated_deduplication_window = 1000;
```

A row is one measurement: its time, the node UUID of the hub, the Icinga host and service (empty
for a host check), the label of the performance data, its value, and its unit (empty where it
has none). The deduplication window turns a batch the export sends again, under its token, into
one insert. The operator grants the user of the export the right to insert into the table and
nothing else, such as with `GRANT INSERT ON imedge.measurements TO imedge_export`, and sets the
retention and the replication of the table in ClickHouse. The table has no tenant column and
holds the measurements of every tenant's hosts, so the operator grants the right to read it only
to those who may see all of them.

## The compatibility contract on the hub's local socket

The suite runs against the socket of the hub in MySQL mode (Q-5) in two passes: every case that
names a target, with an edge node linked over the hub link as the target, and the cases of the
hub's own methods, `inventory.*`, `metricStore.*`, `metrics.*`, `node.*`, and `rrd.*`, with the
hub as the node and its own metric store of `[icinga]` as the store. `tests/local_socket.rs` of
`imedge-hub` runs both but the walks, the scenarios, and the discovery, which need the device of
the suite's fixture and the responders at port 161; `crates/imedge-contract-tests/rust-hub.py`
runs the whole suite, and its run of 2026-12-05 gave the outcomes below. The case of
`snmp.scenario` past the bound of an answer came after that run; the script expects it as its one
skip of the edge node (`EDGE_SKIPS`), since the bench holds no device with such a table. The two
cases of `peer-link*` do not run: they record a peer link of the PHP mesh, which the hub does not
have, and are deviations by the ticket. The methods themselves, `cases/methods.json`, are those
the hub answers, and `node.getAvailableMethods` names them.

**For the edge node, through the hub link, in the run of 2026-12-05: every case passes.**

- `node.getIdentifier`: the node as target; an unknown target.
- `metrics.getStores`: the node as target; an unknown target.
- `node.getName`: the node as target; an unknown target.
- `node.getAvailableMethods`: the node as target; an unknown target.
- `node.getFeatures`: the node as target; an unknown target.
- `node.getConnections`: the node as target; an unknown target.
- `node.getSettings`: the node as target; an unknown target.
- `node.listListeners`: the node as target; an unknown target.
- `node.streamDbChanges`: an unknown target.
- `node.getDbStream`: as Icinga Web 2 asks, without a position; before +; at the first position,
  only that entry; before 0-0; before -; an invalid position; an unknown target.
- `metricStore.getFilesScheduledForDeletion`: the store as target; an unknown target.
- `metricStore.scheduleForDeletion`: no files; a file that does not exist; a file that is no object;
  an unknown target.
- `rrd.pending`: a file of the store; a file that does not exist; an unknown target.
- `rrd.first`: the first RRA; an RRA the file lacks; an unknown target.
- `rrd.last`: a file of the store; a file that does not exist; an unknown target.
- `rrd.calculate`: the last hour of a file; a file that does not exist; an unknown target.
- `rrd.data`: an export of the last hour; an invalid command; an unknown target.
- `rrd.graph`: an SVG of the last hour; an SVG read without rrdcached, as the previews of a file's
  data sources ask; an invalid command; a graph into a file is refused; an unknown target.
- `rrd.flush`: a file of the store; a file that does not exist; an unknown target.
- `rrd.forget`: a file of the store; a file that does not exist; an unknown target.
- `rrd.flushAndForget`: a file of the store, true where rrdcached held it; a file that does not
  exist; an unknown target.
- `rrd.delete`: a file that does not exist; without a file; an unknown target.
- `snmp.getScenarioDefinitions`: the node as target; an unknown target.
- `snmp.getKnownTargetsHealth`: the node as target; an unknown target.
- `snmp.scenario`: a device, address as ip:port; address as object and no device, as the discovery
  view sends it; an unknown scenario; a device that does not answer; an unknown target.
- `snmp.scenarioObject`: a device, address as ip:port; an unknown target.
- `snmp.triggerScenario`: a known device; an unknown scenario; an unknown device; an unknown target.
- `snmp.walk`: address as object, as RemoteSnmpClient sends it; address as ip:port; an unknown
  target.
- `snmp.scanRanges`: three responders; an unknown credential; an unknown target.
- `snmp.getDiscoveryJobs`: until the job finished; an unknown target.
- `snmp.getDiscoveryJobResults`: the finished job; an unknown job; an unknown target.
- `snmp.streamDiscoveryJobResults`: from 0-0; after the offset of the last answer; from +, the last
  result; from -; an unknown target.
- `snmp.stopDiscoveryJob`: the finished job; an unknown job; an unknown target.
- `snmp.deleteDiscoveryJobResults`: the finished job; the job once deleted; an unknown target.
- `inventory.shipConfigForLocalFeatures`: the node as target; an unknown target.
- `inventory.shipConfigForConnectedPeers`: the node as target; an unknown target.

**For the hub itself and its own metric store: every case passes but the ten deviations.**

- `node.getIdentifier`: the local node; the node as target; an unknown target.
- `metrics.getStores`: the node as target (deviates, D1); an unknown target.
- `node.getName`: the node as target; the local node; an unknown named parameter; an unknown target.
- `node.getAvailableMethods`: the node as target; an unknown target.
- `node.getFeatures`: the node as target (deviates, D2); an unknown target.
- `node.getConnections`: the node as target; an unknown target.
- `node.getSettings`: the node as target; an unknown target.
- `node.listListeners`: the node as target; an unknown target.
- `node.streamDbChanges`: from 0-0 (deviates, D3); after a position (deviates, D3); from +, the last
  entry (deviates, D3); from - (deviates, D3); without a position (deviates, D3); an unknown target.
- `node.getDbStream`: as Icinga Web 2 asks, without a position (deviates, D4); before + (deviates,
  D4); at the first position, only that entry (deviates, D4); before 0-0; before -; an invalid
  position; an unknown target.
- `metricStore.getFilesScheduledForDeletion`: the store as target; an unknown target.
- `metricStore.scheduleForDeletion`: no files; a file that does not exist; a file that is no object;
  an unknown target.
- `rrd.pending`: a file of the store; a file that does not exist; an unknown target.
- `rrd.first`: the first RRA; an RRA the file lacks; an unknown target.
- `rrd.last`: a file of the store; a file that does not exist; an unknown target.
- `rrd.calculate`: the last hour of a file; a file that does not exist; an unknown target.
- `rrd.data`: an export of the last hour; an invalid command; an unknown target.
- `rrd.graph`: an SVG of the last hour; an SVG read without rrdcached, as the previews of a file's
  data sources ask; an invalid command; a graph into a file is refused; an unknown target.
- `rrd.flush`: a file of the store; a file that does not exist; an unknown target.
- `rrd.forget`: a file of the store; a file that does not exist; an unknown target.
- `rrd.flushAndForget`: a file of the store, true where rrdcached held it; a file that does not
  exist; an unknown target.
- `rrd.delete`: a file that does not exist; without a file; an unknown target.
- `inventory.shipConfigForLocalFeatures`: the local node; the node as target; an unknown target.
- `inventory.shipConfigForConnectedPeers`: the local node; the node as target; an unknown target.

The deviations, each with its reason and the PHP node's response:

- **D1**, `metrics.getStores` with the hub as the target: the hub answers its own metric store,
  named `icinga`, which holds the performance data of Icinga 2; the PHP hub's node answers its
  store `snmp` of the SNMP feature it runs itself. The hub polls no target, so it has no such
  store. Not among the deviations the ticket names; it needs the maintainer's acceptance.
- **D2**, `node.getFeatures` with the hub as the target: the hub answers the features
  `inventory` and `metrics`, as a node of the role hub; the PHP hub's node answers `inventory`,
  `metrics`, and `snmp`, since it polls targets itself. Not among the deviations the ticket names;
  it needs the maintainer's acceptance.
- **D3**, the five cases of `node.streamDbChanges` that name the hub: the hub answers `-32601
  Method node.streamDbChanges does not exist`; the PHP node answers the entries of its stream
  after the position. The hub's local socket answers no read of the change stream that the PHP
  hub alone makes
  ([ARC-php-schema-in-shared-crate §9](adr/ARC-php-schema-in-shared-crate.md)); a deviation the
  ticket names.
- **D4**, three cases of `node.getDbStream` that name the hub and expect entries: the hub keeps
  no change stream of its own, so it answers an empty result; the PHP hub's node answers the
  entries of its own Redis stream, those of its metric store's files among them. The same cases
  pass for an edge node, whose stream the hub reads backwards over the hub link and shows in the
  PHP hub's tables (ARC-php-schema-in-shared-crate §9); a deviation the ticket names for the
  reads that section does not let the hub answer.

Where the hub passes a call on, its answers differ from the PHP node's in ways no case records.
None is a failed case, and each needs the maintainer's acceptance:

- A page of `snmp.walk` through the hub holds at most 1,000 bindings, the bound of a walk over the
  hub link (API-hub-calls-edge-nodes §4), whatever `limit` asks; the client asks on with
  `nextOid`, as after any page.
- `snmp.streamDiscoveryJobResults` through the hub waits at most 10 seconds for candidates
  (`STREAM_BLOCK_AT_MOST`), a third of a call's deadline, where the PHP node waits as long as
  `blockMs` asks.
- The node does not log the cut of a discovery job's results asked through the hub
  (`Discovery::first_cut`), since the hub reads the candidates of a job by position.
- A failure of a walk or a scenario other than a silent target and an address outside the allowed
  networks keeps the node's text, which differs from the PHP node's as the node's own socket's
  does. The two named come back as the PHP node and the node's own socket answer them, by their
  kind.
- `snmp.scenario` and `snmp.walk` through the hub need the address of a target that the hub's
  current assignment gives the node, since a call over the hub link names the target by its UUID:
  an address the node polls otherwise, or one written into the database since the last
  assignment, is refused with the node's text `Poller has no target for: <address>`.
- `snmp.walk` and `snmp.scenario` ignore `credentialUuid`: the node asks the target with the
  target's own credential, as the edge node's own socket does (`SnmpManagement::target`). The PHP
  node asks with the credential the call names. The hub does not honour it, since then a caller
  would choose which stored credential the node sends to a target's address, against the rule of
  `snmp_management.rs` that no caller has a stored credential sent elsewhere (Q-4).
- An rrdtool command of `rrd.graph` or `rrd.data` through the hub takes at most 64 KiB, the bound
  of a call over the hub link (API-hub-calls-edge-nodes §4); the node's own socket takes a request
  of up to 16 MiB, and the PHP node any. The module writes commands of a few KiB, so the bound is
  not met in use.
- `rrd.calculate` through the hub makes one call over the hub link for each file, one after the
  other, where the node's own socket reads all files in one request. The answer is the same; it
  takes one round trip of the link for each file. One call for all files would need a further
  operation, whose answer the files would grow past the bound of an answer.
- The module calls nothing after a form deletes a target, so the edge node drops the target at
  the hub's next comparison, within `compare_interval` of `[store.mysql]`, not at once. The PHP
  hub ships nothing after a delete either: it sends a node its targets only at the ship calls,
  which the module makes after a store, and at its own start
  (im-edge/inventory-feature@5701d2b, `InventoryRunner`). Its edge node keeps polling the deleted
  target until the next store of any target. The hub drops it sooner, so this is no deviation in
  what Icinga Web 2 sees, only in when the node stops polling.

## How it runs

systemd starts `/usr/bin/imedge run --config /etc/imedge/node.toml` as the user `imedge`. The
program loads the file and refuses a role the build does not carry, the roles hub and all-in-one,
and an edge node with the settings of a hub-only PHP feature (ARC-roles-and-protocol-crates §9). It
registers the signal handlers, opens the state store, starts the rrdcached of each metric store,
which report their RRD files to the state store, those not reported yet at the start and every
five minutes, binds the local socket of the compat RPC, starts the writer of the measurement
queue, the peer links of `[mesh]` on a tokio runtime of their own, through which the compat RPC
calls other nodes and answers the peers with the peer role, the scheduler of the `[[scenarios]]`
an edge node holds, sends `READY=1` with a status line to `NOTIFY_SOCKET`, and waits.
Measurements go through the queue to the metric store; events go to the journal, and so does a
stats line of polls,
queued, dropped, and written measurements, every minute where it changed. On SIGTERM or SIGINT it
sends `STOPPING=1`, waits for the polls in flight, writes what is queued, stops the socket and
rrdcached, and exits with 0. Between runs it keeps the RRD files and their inventory, and the
state store with the inventory records and the change stream. On an
edge node the SNMP adapter polls the targets its hub hands it by their plans; `[bench]` without
`credential` polls the scenarios it names on every target without device profiles. A schedule's
collector leaves the adapter running for the next one; the node stops the adapter as it stops.

The configuration comes from `imedge init`, which the operator runs on a new host, or from
`imedge import-php`, which reads the home directory of a PHP node: `.imedge/node.json`, the links
under `.imedge/features-enabled/`, the settings under `.imedge/feature/`, each registered metric
store, and `IMEDGE_SOCKET` of the unit's environment files. The settings of the PHP features and
metric stores are kept as found, under `[features.<name>]` and `[metric-stores."<directory>"]`,
until the ticket of each reads them. Run as root, `import-php` refuses a directory of the PHP
node that every user may write to without the sticky bit, and so does the import step of
`migrate-php` (SEC-root-commands-walk-and-give). Both refuse one that a user other
than root and the service user owns (SEC-root-commands-walk-and-give). `import-php` has
no service user and gives nothing: its walk, `Walker::reading_from`, trusts the owner of `--home`
from the home down, which `import_php::home_of` reads with the home's inode from its descriptor,
and only root outside it. Both commands write a new file of mode
0640 owned by the group `imedge`, which the service runs as. `output.rs` writes it, as for `init`,
through the walk of `no_follow` (`write_new_named`), and the import reads the files of
`--env-file` so too: no link is followed, and run as root each directory on the way must pass
both rules, with the user each command trusts (SEC-root-commands-walk-and-give). `migrate-php`
checks `--output` so before it writes anything (`check_new_named`).

`imedge migrate-php` switches a stopped PHP edge node to this node
([OPS-edges-switch-one-by-one](adr/OPS-edges-switch-one-by-one.md)): the import above, plus
`[mesh]` with the PHP node's certificate, key, and the hub's CA copied into `<home>/pki` and the
hub's UUID for each connection (`--peer`). `php_node` of the PHP-hub adapter reads the PHP node's
Redis dumps, each loaded by a Redis server of its own on a copy: the last position of the node's
change stream, the rows the node wrote to the hub, a hash per table beside the stream, and each
metric store's map from measured instance to file. `hub_db` reads the position the hub stored for
the node, `datanode.db_stream_position`, through the `mysql` client, unless the operator names
it with `--hub-position` (`HubSource`); the migration refuses a hub
below the PHP node's last position unless `--force`, and the higher of the two becomes the state
store's floor and its horizon (`RedbStateStore::start_above_lacking`). The node's own hub that
asks from below the horizon, which a trim also raises, gets one warning in the journal
(`StreamMethods`), since it misses the entries in between.
`Translation::adopted` (`rows.rs`) takes each row back into the record of the scenario that
yields its type, with its values where the translation writes it again byte for byte and with its
key alone otherwise, and the state store adopts them unconfirmed (`StateStore::adopt_unconfirmed`):
the node's first poll of a target updates a row that changed, and the rows no scenario yields go
once every scenario of the target got its whole answer. `RrdStore::adopt` records the files with
the PHP node's UUIDs, and the state store adopts their records without entries in the change
stream (`StateStore::adopt`, `MetricFileRecords::adopted`), so that no start report sends them
again; their definitions take their entries. An adopted file names its
target by the hub's UUID until the hub hands the target; `RrdStore::readdress` then names it by the
address, before the target's first poll. The migration runs as root in the service user's
directories, so it opens each directory from `/` with `O_NOFOLLOW` (nix's `openat`, refusing a
`..`; the module `no_follow` of the node). It reads the PHP node's files so: the import its
configuration, and `php_node` its certificate, key, CA, and dumps through the `NodeFiles` the
migration passes, refusing a link, an entry that is no regular file, and a second hard link. The
`NodeFiles` also names the user the `redis-server` of a dump runs as (`dump_reader`), the service
user where the migration runs as root, and a store's map names only files of the layout
(`imedge_adapter_rrd::is_filename`). It
creates the files it writes with `O_CREAT|O_EXCL|O_NOFOLLOW`; the state store opens the file so
created (`RedbStateStore::open_file`). Each store's rrdcached runs as the service user where the
migration runs as root (`RunAs` of the RRD adapter, std's `CommandExt::uid` and `gid`), in
directories the migration's walk made for it and gave to that user first (`ready_store`), so
its journal and RRD files are the service user's. The migration gives the service user only what
its walk made, through the walk module `no_follow` and the descriptor it opened
(SEC-root-commands-walk-and-give): the key, the certificate, the CA certificate, the state store, a
dump reader's private directory and its copy (`NodeFiles::private_dir`), and each store's
inventory, which the RRD adapter writes through the store's descriptor
(`composition::open_metric_stores_through`, `RrdMetricStores::open_through`). Run as root, it
refuses a directory of its walk that every user may write to without the sticky bit, a store,
rrdcached's directories, and the directories of the PHP node's files it reads among them
(SEC-root-commands-walk-and-give), and each of them that a user other than root and
the user of `--owner` owns (SEC-root-commands-walk-and-give). rrdcached's socket and a
dump's Redis socket are still opened by path. After each connect to the socket of
rrdcached or of a dump's Redis server, the adapter that started it sends nothing until the peer of
the socket (`SO_PEERCRED`) shows the process it started; a socket the service user put there is
refused before the first command, and a dump reader sends it no `SHUTDOWN`
(SEC-helper-sockets-guarded).
Both run in the process that util-linux `setsid` was started in, rrdcached with `-g`; the Dev
Container's `redis-server`, `bench/redis-server-shim`, `exec`s the real server for this. Text
of the service user's choosing that reaches root's terminal, such as a refused file name, a
Redis reply in an error, or rrdcached's messages, goes through `imedge_app::text::printable`,
which writes out every control character but a newline and a tab. The configuration is the
exception: TOML keeps the C1 controls as they are, and escaping them would change a literal
string, so the README has it written to `--output`, not to root's terminal.
The migration reads and checks everything first and writes only then, so a
failed run leaves nothing a rerun trips over; it writes none of the PHP node's files, so
`packaging/imedge-rollback-php.sh` (installed as `imedge-rollback-php`) takes a node back by
installing again the PHP packages the switch recorded, moving the Rust node's own files aside, and
starting the PHP node again. It stops and disables the socket unit of traps before the service and
moves it aside too, since a trap on its port would start `imedge.service` again, the PHP node's
service of the same name included. The package list, the list
of the metric stores, and the files moved aside live in `/var/lib/imedge-rollback`, a directory of
root's alone: root installs what the list names, so the script refuses a list that the service user
could have written, and a name other than `imedge-<lower-case letters, digits, and hyphens>`.

`imedge-shadow-compare`, a program of the PHP-hub adapter because it names the hub's tables, holds
the rows the hub wrote for the targets of a PHP and a Rust edge node, paired by address, and the
series of their RRD files against each other within a tolerance (`compare.rs`), through the `mysql`
client and `rrdtool fetch`. The runbook of the shadow operation, the switch, and the rollback is in
the README; `crates/imedge-contract-tests/switch-edge.py` runs it against the PHP hub of
`php-mesh.py`.

The shadow operation of the hub runs the Rust hub beside the PHP hub, on a copy of its database in
MySQL mode or on its import in SQLite mode, fed by the same Rust edge nodes, each of which follows
the PHP hub and compares the Rust hub's assignment, naming each difference in its log and in its
acknowledgement, which the Rust hub logs (`compared` in `imedge-adapter-hub-link`, built on
`imedge_app::distribution::differences`); it keeps the Rust hub's last assignment and compares it
again, in its log, whenever the PHP hub's targets change (`Watched`). `imedge-hub compare` is a
command of the hub's program, not of `imedge-shadow-compare`: that program belongs to the PHP-hub
adapter, which the edge wires, and the hub's schema would put hub-only code into the edge's build.
The comparison of RRD series within a tolerance lies in `imedge_domain::series`, which both
comparisons use; an adapter may not depend on another. The README's runbook *Shadow operation of the
hub* says how to set it up, check it, take the copy or the import again, and stop it;
`crates/imedge-contract-tests/shadow-hub.py` follows it in MySQL mode against the PHP hub of
`php-mesh.py`.
