# ARC-roles-and-protocol-crates: Ports and adapters, one composition root and program per role, protocol crates that know no core

- **Status:** 🟢 accepted
- **Date:** 2026-12-23
- **Deciders:** Project maintainer
- **Applies to:** all crates under `crates/`, and the node configuration

## Context

The node talks to many technologies: SNMP and further collectors, rrdcached, MySQL, the mesh,
the hub link, Icinga 2 and Icinga Web 2, and REST clients. G-1 and G-3 compare domain behaviour
with the PHP node, which needs a domain that runs without infrastructure. G-7 asks for an
interface free of Icinga, SQL, and Redis terms. The target architecture is in the
[reference](../reference/de/zielarchitektur.md). The fitting entry of the catalogue is
[ports and adapters](../../.agents/skills/propose-adr/concepts/ports-and-adapters.md). Its *Does
not fit* names a team that will not keep the split: "without its test, it erodes".

The analysis found edge and central duties mixed in the PHP node: an edge node with the inventory
feature holds central database credentials ([reference](../reference/de/analyse.md)). Many of
today's PHP installations run everything on one node. A boundary between the roles that the
dependency graph holds is stronger than one of feature gates: a crate that does not depend on the
adapters of the other role cannot wire them. So each role has a composition crate and a program
of its own: `imedge-node` builds `imedge` for the edge, and `imedge-hub` builds `imedge-hub` for
the hub. An all-in-one installation runs both programs on one host.

A composition root is where the split erodes, because a use case there has no port to fake. Its
tests then run processes or none. The comparison of two hubs in shadow operation and the switch
of the hub are such commands, and G-4 and Q-5 rest on the comparison. They run as use cases of the
application crate behind ports. Their processes, such as `rrdtool` and a shell, run in adapters.

The maintainer builds a discovery solution: network and host inventory, topology, and allowed
communication, around a hexagonal core that knows no protocol and no vendor. Monitoring is one of
its modules. This project provides the active monitoring part and the protocol building blocks
that both projects share: SNMP, ICMP, and TCP (G-12, G-13). An adapter depends on the application
crate, and with it on this project's targets, tenants, scenarios, and the vocabulary of the PHP
node. So the code of a protocol stands in a crate of its own beside the core: `proto-snmp`,
`proto-icmp`, and `proto-tcp`. Each adapter of a protocol, `imedge-adapter-snmp`,
`imedge-adapter-icmp`, and `imedge-adapter-tcp`, translates between its protocol crate and the
application crate. The vocabulary of SNMP in `imedge-app` keeps the device profile's vendor
rules, such as the VDOM of a FortiGate in `SnmpCredential::in_context`.

The crates `imedge-wire` and `imedge-link` depend on no crate of this workspace either. They serve
the mesh and the hub link, not a monitored device, and are no protocol crates.

## Decision

We will shape the code as ports and adapters, wired by one composition crate and program per role
that holds no use case, with protocol crates that depend on no crate of the core.

**The core and the adapters:**

1. The domain crate must hold the models and the logic. It must perform no I/O.
2. The domain crate must not depend on a crate of tokio, sqlx, redb, rustls, reqwest, axum, or any
   collector library.
3. The application crate must hold the use cases and the port traits. It must depend only on the
   domain crate and pure utility crates.
4. Each adapter crate must implement one or more port traits. It must depend on the application
   crate. It may depend on protocol crates.
5. An adapter crate must not depend on another adapter crate.

**The roles:**

6. The edge role must wire the collectors, the local metric store, the state store, the peer
   links, and the local socket.
7. The hub role must wire the inventory repository, the configuration distribution, the Icinga
   ingest, the CA, REST, and the compat RPC.
8. An all-in-one installation must run the program of the edge and the program of the hub on one
   host, each as a service of its own, connected through the mesh as any edge node and hub are.
9. An edge node must hold no database credentials and no credentials of targets assigned to
   another node.

**The composition crates:**

10. Each role must have a composition crate of its own that builds a program of its own: the edge
    `imedge-node` with the program `imedge`, the hub `imedge-hub` with the program `imedge-hub`.
    - The domain, the application crate, the wire format, and the adapters both roles use must be
      shared crates.
    - Neither composition crate may depend on the other, nor on an adapter only the other role
      wires.
11. Only the composition crates of clause 10 may wire adapters to ports: `imedge-node` for the
    edge, and `imedge-hub` for the hub.
12. The configuration must name the role. The edge's program must refuse a configuration of the
    role hub.
13. A composition crate must read its configuration, build the adapters, and hand them to use
    cases. It must map each command of its program to a use case.
14. A composition crate must hold no use case. The logic of a command must be a use case of the
    application crate behind ports. Examples are the comparison of two hubs and the switch of the
    hub.
15. A composition crate must start no process outside its tests. Outside tests, only an adapter
    may start a process, behind a port. Examples are `rrdtool`, a shell, and another program of
    this project.

**The protocol crates:**

16. A protocol crate must hold the client side or the receiving side of one network protocol
    family toward monitored devices. The protocol crates are those of SNMP, ICMP, and TCP.
17. A protocol crate must define the types of its interface itself.
18. A protocol crate must not depend on a crate of this workspace other than a protocol crate. It
    must not depend on a crate of Icinga or on a crate of the discovery solution.
19. A protocol crate must hold no rule of a vendor, a device profile, a scenario, a tenant, or a
    monitoring system. The caller passes what such a rule decides, such as a context name or the
    objects of a sweep.
20. A protocol crate must offer no operation that writes to a monitored device
    ([SEC-collectors-only-read](SEC-collectors-only-read.md)).
21. An adapter crate that builds on a protocol crate must translate between the types of the
    protocol crate and the types of the application crate. The sockets, the encoding, the
    security, the retries, and the caches of the protocol must stay in the protocol crate.

**Out of scope:**

- which ports exist; the ADRs of the categories API and DAT add them. How a use case that a single
  command runs is cut into ports is the change's to decide;
- high availability of the hub;
- the support of the PHP hub, which the Cargo feature `php-hub` of `imedge-node` lets a build leave
  out, and whether to split its adapter;
- where a protocol crate lives and how it is released;
- whether `imedge-wire` and `imedge-link` become protocol crates;
- the scenario engine and the recorded walks.

## Latitude

- What counts as a pure utility crate: `docs/CONVENTIONS.md`, set by the golden path.
- Whether the hub's use cases stand in modules of the application crate or in a crate of their
  own beside it needs no ADR while clause 3 holds for that crate.
- Whether the shared parts of the mesh move into a crate of their own needs no ADR while clause 10
  holds.
- How a protocol family is cut into protocol crates, such as one SNMP crate or a crate of the
  client and one of the receiver, needs no ADR while clauses 16 to 20 hold for each.

## Alternatives considered

- **Layered architecture.** The many adapters on both sides make the inward rule worth its seam.
- **Port the PHP structure.** Features with access to internals and Redis as the feature interface
  are what the analysis found fragile.
- **One composition root, `imedge-node`, wiring every role, the roles chosen by Cargo features.**
  One program and one package, as an earlier decision chose with its single composition root.
  The boundary between the roles is then only as strong as every `cfg` gate, and a mistake
  in a feature list builds hub adapters into an edge binary unnoticed. It did not stand once the
  hub had a composition crate of its own.
- **A third program for all-in-one, both compositions in one process.** It saves a service on
  small installations. It builds, tests, and packages a third combination, and brings back into
  one process the duties the analysis wants apart.
- **One role with every feature on.** It keeps the credential problem the analysis found.
- **Name both composition crates and nothing more.** The cheapest record, but it gives the
  composition roots no rule that a test decides, and the next command of a composition root grows
  a use case of its own again.
- **Keep the transitional commands in the hub's composition root.** The comparison and the switch
  serve the migration from the PHP hub and lose their use once the operator accepts the Rust hub.
  But the shadow operation and the switch run at every installation that migrates, and stay until
  the last installation has switched. Their defects came from the missing seam: a fake store that
  never reached the real path, an `rrdtool fetch` without flushing rrdcached, and refusals after a
  side effect.
- **A third program for the tools of the migration.** A crate and program of their own for
  `compare`, `switch`, and `migrate-php`. It empties the hub's composition root but keeps the use
  cases in a composition root, and it is a third program to package.
- **Every adapter on the application crate, and no protocol crates.**
  An earlier decision chose this: each protocol lives in its adapter, mixed with this
  project's vocabulary. The
  discovery solution would then depend on `imedge-app` and `imedge-domain` to reach SNMP, and with
  them on this project's targets, tenants, scenarios, and the vocabulary of the PHP node. That
  contradicts the protocol-neutral core the discovery solution needs, so it did not stand.
- **Move the SNMP vocabulary of `imedge-app` into the protocol crate, and let the application
  crate use it.** It saves the duplicate of `Oid`, `VarBind`, the values, and the credentials,
  about 250 lines, and the second translation in the adapter. The application crate would then
  depend on a protocol crate, against clause 3. A change of the shared crate's interface would
  reach every use case of SNMP in this project and in the discovery solution at once.
- **One shared crate of all three protocols.** One version and one release. A consumer that needs
  TCP alone builds async-snmp and its cryptography too. The patch of async-snmp would bind every
  consumer of ICMP and TCP.
- **A trait crate of shared ports, which both projects implement.** It moves the port, not the
  protocol: each project would still write its own SNMP client. It shares nothing that costs
  work.

## Sources / Prior art

- The catalogue entry on ports and adapters:
  [ports-and-adapters](../../.agents/skills/propose-adr/concepts/ports-and-adapters.md).
- [Target architecture, sections 3 and 6](../reference/de/zielarchitektur.md): the composition
  root wires the adapters per role and reads the configuration; the roles of edge and hub.
- [Analysis](../reference/de/analyse.md): the central database credentials on an edge node.
- Alistair Cockburn, "Hexagonal architecture" (2005): the adapter translates between the
  technology and the port; the technology itself knows no application.
- The imports of `crates/imedge-adapter-snmp/src/`, `crates/imedge-adapter-icmp/src/lib.rs`, and
  `crates/imedge-adapter-tcp/src/lib.rs`, which translate between the protocol crates and the
  application crate.

## Consequences

- Positive: domain tests run without network or storage; adapters are replaceable.
- Positive: a lean edge program that cannot carry hub adapters; credentials stay central; the
  dependency graph shows the boundary, so a check decides it.
- Positive: the comparison and the switch are tested with fakes of their ports, as every other use
  case is. A new command of a program has one place to go. The rrdtool calls of both roles go
  through one adapter, so a flush or a locale is set once.
- Positive: the discovery solution reaches SNMP, ICMP, and TCP without this project's core. The
  vendor rules of the device profiles stay in the domain and the application crate.
- Negative / trade-offs: more crates and trait boundaries than a direct port. Port traits exist
  for reading RRD series and for controlling services.
- Negative / trade-offs: two programs to package, start, and update; an all-in-one host runs two
  services and a mesh link between them; the mesh and the PKI are wired in two composition crates.
- Negative / trade-offs: the structural test reads the sources of the composition crates, not only
  `cargo metadata`.
- Negative / trade-offs: the SNMP words exist twice, once in the protocol crate and once in the
  application crate. Each adapter on a protocol crate holds a translation, and the SNMP adapter
  holds two: async-snmp into the protocol crate's types inside the protocol crate, and those into
  the application crate's types in the adapter.
- Negative / trade-offs: the trap receiver judges a trap inside the acceptance policy of
  async-snmp by the intake of the application crate. The protocol crate has a callback of its own
  for that judgement, which the adapter implements with the intake.
- Negative / trade-offs: the hooks for tests of the SNMP adapter, `cached_clients` and
  `built_clients`, read caches that live in the protocol crate. `tests/agent.rs` uses them, so the
  adapter keeps them and forwards to hooks of the protocol crate.
- Follow-ups: whether the hub needs high availability; where the protocol crates live, how the
  patch of async-snmp reaches their consumers, and which notices they carry.

## Enforcement

The structural test `crates/imedge-node/tests/architecture.rs` cites this ADR with `Verifies:`:

- `the_workspace_keeps_the_shape_of_ports_and_adapters`, with
  `the_domain_depending_on_tokio_fails`, `a_forbidden_crate_reached_through_another_fails`,
  `the_application_depending_on_an_adapter_fails`, `an_adapter_depending_on_another_adapter_fails`,
  and `an_adapter_without_the_application_crate_fails`, read `cargo metadata` (clauses 1 to 5).
- `each_composition_crate_may_wire_adapters_and_no_other_crate` fails when a crate outside the two
  composition crates wires adapters (clause 11).
- `no_crate_but_the_php_hub_adapter_names_the_php_hub`,
  `the_hub_link_stands_apart_from_the_php_mesh`, and `only_the_hub_wires_the_export_to_clickhouse`
  fail when an adapter is wired by another role than its own (clause 10).
- `the_composition_crates_start_no_process` and `a_composition_crate_that_starts_a_process_is_found`
  read the sources of both composition crates under `src/`. They fail on a use of
  `std::process::Command` outside a `#[cfg(test)]` module (clause 15).
- `the_protocol_crates_depend_on_no_crate_of_the_core_or_icinga`,
  `a_protocol_crate_on_the_core_or_icinga_or_outside_the_workspace_is_found`, and
  `a_dev_dependency_of_a_protocol_crate_on_the_core_is_found` read `cargo metadata` with the
  dev-dependencies. They fail when a protocol crate depends on another crate of this workspace
  than a protocol crate, or on a crate whose name starts with `icinga` (clause 18).
- `no_protocol_crate_names_a_set_request` reads the sources of each protocol crate. It fails on an
  identifier that names an SNMP set request, `SetRequest` among them (clause 20).
- `no_protocol_crate_names_this_node_in_a_string` reads the strings of the `src/` of each protocol
  crate. It fails on `imedge` or `the node`, ignoring case, so that a protocol crate speaks in its
  own words to any caller (part of clauses 16, 17, and 19).

`scripts/check-build.sh` runs `cargo tree` of each composition crate. It fails when one depends on
the other or on an adapter only the other role wires (clause 10). Its self-test
`scripts/test-check-build.sh` cites this ADR with `Verifies:`.

Further tests cite this ADR with `Verifies:`:

- The roles and their configuration (clauses 6 to 9 and 12): `crates/imedge-domain/src/node.rs`,
  `crates/imedge-node/src/config.rs`, `crates/imedge-node/src/main.rs`,
  `crates/imedge-hub/src/config.rs`, `crates/imedge-adapter-compat/src/node.rs`,
  `crates/imedge-node/tests/service.rs`, `crates/imedge-node/tests/scenarios.rs`,
  `crates/imedge-node/tests/import_php.rs`, `crates/imedge-node/tests/migrate_php.rs`,
  `crates/imedge-hub/tests/service.rs`, `crates/imedge-hub/tests/icinga.rs`,
  `crates/imedge-hub/tests/compare.rs`, and `crates/imedge-hub/tests/switch.rs`.
- The hub's Icinga ingest (clause 7): `crates/imedge-app/src/performance.rs`,
  `crates/imedge-adapter-icinga/src/api.rs`, `crates/imedge-adapter-icinga/src/perfdata.rs`,
  `crates/imedge-adapter-icinga/tests/icinga2.rs`, and
  `crates/imedge-adapter-icinga/tests/spool.rs`.
- The use cases that a command of a composition crate runs, tested with fakes of their ports
  (clauses 13 and 14): `crates/imedge-app/src/run.rs`, `crates/imedge-app/src/snmp_targets.rs`,
  `crates/imedge-app/src/switch.rs`, `crates/imedge-node/src/snmp_targets.rs`,
  `crates/imedge-node/src/peer_links.rs`, and `crates/imedge-node/tests/service.rs`.
- The protocol crates on their own types (clauses 16, 17, and 19):
  `crates/proto-icmp/tests/echo.rs`, `crates/proto-snmp/tests/sweep.rs`, and
  `crates/proto-tcp/tests/checker.rs`.

**Not mechanically decidable:** clauses 13 and 14, whether code of a composition crate is wiring or
a use case. The review of a change to a composition crate holds them. This repository does not
know the crates of the discovery solution, so no test decides that part of clause 18. Clauses 16,
17, 19, and 21 ask whether a type or a rule belongs to the protocol or to the application; the
test of the strings decides only the words of this node. The review of a change to a protocol
crate or to an adapter on one holds them.
