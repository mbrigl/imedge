# ARC-protocol-crates-beside-the-core: Ports and adapters, wired by a composition root per role, with protocol crates that know no core

- **Status:** 🟢 accepted
- **Date:** 2026-12-23
- **Deciders:** Project maintainer
- **Applies to:** all crates under `crates/`
- **Supersedes:** [ARC-composition-roots-only-wire](ARC-composition-roots-only-wire.md)

## Context

The maintainer builds a discovery solution: network and host inventory, topology, and allowed
communication, around a hexagonal core that knows no protocol and no vendor. Monitoring is one of
its modules. This project provides the active monitoring part and the protocol building blocks
that both projects share: SNMP, ICMP, and TCP. The specification's draft of 2026-12-22 states
this as a goal.

[ARC-composition-roots-only-wire](ARC-composition-roots-only-wire.md) knows four kinds of crate:
the domain crate, the application crate, adapter crates, and composition crates. Its clause 4
makes every adapter depend on the application crate. So the code of a protocol lives in an
adapter today, mixed with the vocabulary of this project. The evidence, at `main` `ee33bbdd`:

- `imedge-adapter-snmp` (2,158 lines under `src/`) imports from `imedge-app` the port traits
  `SnmpPort` and `DiscoveryPort` and the sweep types `Pacing`, `Sweep`, `SweepAddress`,
  `SweepProgress`, `SweepState`, `Answered` (`ports.rs`); the SNMP words `Oid`, `SnmpValue`,
  `VarBind`, `SnmpCredential`, `Security`, `AuthProtocol`, `PrivProtocol`, `Secret`,
  `SnmpError`, `SnmpOperation`, `SnmpResult`, `SnmpTarget` (`snmp.rs`); the trap intake
  `TrapIntake`, `Claim`, `Level`, `Users` (`traps.rs`); and the helpers `sync::lock` and
  `clock::now_ms`. From `imedge-domain` it imports `DISCOVERY_OIDS` and `Trap`, `TrapBinding`,
  `TrapKind`, `TrapVersion`.
- `imedge-adapter-icmp` (497 lines) and `imedge-adapter-tcp` (319 lines) implement the port
  `PollCollector` directly on the domain's `Request`, `Target`, `RawValue`, `RawValues`, and
  `scenario::raw`, with `Answer` and `sync::lock` of the application crate; the TCP adapter also
  reads `scenario::TcpConnect`. Neither has a type of its
  own for what it sends or what it hears.
- The vocabulary of SNMP in `imedge-app` depends on the domain: `SnmpCredential::in_context`
  takes the device profile's `ContextRule` and `UserRule`, which carry vendor rules such as the
  VDOM of a FortiGate (`snmp.rs`, its test `a_fortigate_names_a_vdom_by_the_user_or_the_community`).

The crates `imedge-wire` and `imedge-link` already depend on no crate of this workspace. No ADR
names them as a kind of crate. They serve the mesh and the hub link, not a monitored device.

## Decision

We will keep ports and adapters wired by one composition root per role, and add protocol crates
that depend on no crate of the core.

1. The domain crate must hold the models and the logic. It must perform no I/O.
2. The domain crate must not depend on a crate of tokio, sqlx, redb, rustls, reqwest, axum, or any
   collector library.
3. The application crate must hold the use cases and the port traits. It must depend only on the
   domain crate and pure utility crates.
4. Each adapter crate must implement one or more port traits. It must depend on the application
   crate. It may depend on protocol crates.
5. Only the composition crates of [ARC-roles-by-composition §5](ARC-roles-by-composition.md) may
   wire adapters to ports: `imedge-node` for the edge, and `imedge-hub` for the hub.
6. An adapter crate must not depend on another adapter crate.
7. A composition crate must read its configuration, build the adapters, and hand them to use
   cases. It must map each command of its program to a use case.
8. A composition crate must hold no use case. The logic of a command must be a use case of the
   application crate behind ports. Examples are the comparison of two hubs and the switch of the
   hub.
9. A composition crate must start no process outside its tests. Outside tests, only an adapter
   may start a process, behind a port. Examples are `rrdtool`, a shell, and another program of
   this project.
10. A protocol crate must hold the client side or the receiving side of one network protocol
    family toward monitored devices. The protocol crates are those of SNMP, ICMP, and TCP.
11. A protocol crate must define the types of its interface itself.
12. A protocol crate must not depend on a crate of this workspace other than a protocol crate. It
    must not depend on a crate of Icinga or on a crate of the discovery solution.
13. A protocol crate must hold no rule of a vendor, a device profile, a scenario, a tenant, or a
    monitoring system. The caller passes what such a rule decides, such as a context name or the
    objects of a sweep.
14. A protocol crate must offer no operation that writes to a monitored device
    ([SEC-collectors-only-read](SEC-collectors-only-read.md)).
15. An adapter crate that builds on a protocol crate must translate between the types of the
    protocol crate and the types of the application crate. The sockets, the encoding, the
    security, the retries, and the caches of the protocol must stay in the protocol crate.

**Out of scope:**

- where a protocol crate lives and how it is released;
- whether `imedge-wire` and `imedge-link` become protocol crates;
- the scenario engine and the recorded walks;
- which ports exist; the ADRs of the categories API and DAT and the plan add them.

## Latitude

- What counts as a pure utility crate: `docs/CONVENTIONS.md`, set by the golden path.
- Whether the hub's use cases stand in modules of the application crate or in a crate of their
  own beside it needs no ADR while clause 3 holds for that crate.
- How a protocol family is cut into protocol crates, such as one SNMP crate or a crate of the
  client and one of the receiver, needs no ADR while clauses 10 to 14 hold for each.

## Alternatives considered

- **Keep the protocols in their adapters.** No work, and the node behaves as before. The
  discovery solution would then depend on `imedge-app` and `imedge-domain` to reach SNMP, and
  with them on this project's targets, tenants, scenarios, and the vocabulary of the PHP node.
  That contradicts the protocol-neutral core the discovery solution needs.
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

- [ARC-composition-roots-only-wire](ARC-composition-roots-only-wire.md), whose clauses 1 to 9
  stand here, clause 4 extended by one sentence.
- [ARC-roles-by-composition](ARC-roles-by-composition.md), clause 5.
- The catalogue entry on ports and adapters:
  [ports-and-adapters](../../.agents/skills/propose-adr/concepts/ports-and-adapters.md).
- Alistair Cockburn, "Hexagonal architecture" (2005): the adapter translates between the
  technology and the port; the technology itself knows no application.
- The imports of `crates/imedge-adapter-snmp/src/`, `crates/imedge-adapter-icmp/src/lib.rs`, and
  `crates/imedge-adapter-tcp/src/lib.rs` at `ee33bbdd`, as the Context lists them.

## Consequences

- Positive: the discovery solution reaches SNMP, ICMP, and TCP without this project's core.
- Positive: the vendor rules of the device profiles stay in the domain and the application crate,
  where they are today.
- Negative / trade-offs: the SNMP words exist twice, once in the protocol crate and once in the
  application crate. Each adapter on a protocol crate holds a translation, and the SNMP adapter
  holds two: async-snmp into the protocol crate's types inside the protocol crate, and those into
  the application crate's types in the adapter.
- Negative / trade-offs: the trap receiver judges a trap inside the acceptance policy of
  async-snmp by the intake of the application crate. The protocol crate needs a callback of its
  own for that judgement, which the adapter implements with the intake.
- Negative / trade-offs: the hooks for tests of the SNMP adapter, `cached_clients` and
  `built_clients`, read caches that move into the protocol crate. `tests/agent.rs` uses them, so
  the adapter keeps them and forwards to hooks of the protocol crate.
- Follow-ups: the flip of the status lines moves the `Verifies:` markers of
  ARC-composition-roots-only-wire to this ADR. The clause numbers 1 to 9 stay, so a marker keeps
  its clause. The citations in `docs/CONVENTIONS.md`, `docs/ARCHITECTURE.md`, and the comments of
  the crates move too.
- Follow-ups: where the protocol crates live, how the patch of async-snmp reaches their
  consumers, and which notices they carry.

## Enforcement

The structural test `crates/imedge-node/tests/architecture.rs` carries over the tests of
ARC-composition-roots-only-wire for clauses 1 to 9. A new test of the same file reads `cargo
metadata`. It fails when a protocol crate depends on another crate of this workspace than a
protocol crate (clause 12). It fails when a protocol crate depends on a crate whose name starts
with `icinga` (clause 12). A second new test
reads the sources of each protocol crate. It fails on an identifier that names an SNMP set
request, `SetRequest` among them (clause 14). Each of these tests cites this ADR with
`Verifies:`.

**Not mechanically decidable:** this repository does not know the crates of the discovery
solution. So no test decides that part of clause 12. Clauses 10, 11, 13, and 15 ask whether a type
or a rule belongs to the protocol or to the application. The review of a change to a protocol
crate or to an adapter on one holds them.
