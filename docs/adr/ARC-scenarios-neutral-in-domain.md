# ARC-scenarios-neutral-in-domain: Scenarios separate source, mapping, and destination, and stay in the domain

- **Status:** 🟢 accepted
- **Date:** 2026-12-23
- **Deciders:** Project maintainer
- **Applies to:** scenarios, collectors, and the mapping in the domain: `crates/imedge-domain/src/scenario.rs`, `crates/imedge-domain/src/scenario/`, `crates/imedge-domain/src/profile.rs`, `crates/imedge-domain/src/profile/`, `crates/imedge-domain/src/recorded_walk.rs`, `scenarios/`, `profiles/`, and the walks under `crates/imedge-domain/tests/`

## Context

The scenarios of the PHP node are SNMP-specific. Further techniques follow after the migration,
such as syslog, gNMI, Redfish, and flows (the specification's *Strategy*). Interface counters from
SNMP and gNMI belong in the same metrics.

The scenario engine is `scenario.rs`, `scenario/definition.rs`, and `scenario/mapping.rs` of
`imedge-domain`, with the device profiles of `profile.rs` and `profile/definition.rs`. It reads the
scenario definitions under `scenarios/` and the profiles under `profiles/`. Its output are the
inventory records and the measurements of this project. G-1 holds them to each scenario's golden
file: for a scenario the PHP node runs, the PHP node's output for the same walk. `scenario.rs`
and `schedule.rs` of the domain mirror the PHP project (`Mirrors im-edge/...` markers).

The profiles carry vendor rules: Cisco, Fortinet, Juniper, Huawei, and others, and the context
rules of `ContextRule` and `UserRule`. `recorded_walk.rs` reads the snmprec format of snmpsim into
the domain's `RawValue`. The walks under `crates/imedge-domain/tests/` are synthetic devices,
captured devices, and excerpts of Datadog's `integrations-core` under the BSD 3-Clause licence,
each directory with its notice.

The protocols spoken to devices stand in protocol crates that the discovery solution shares
([ARC-roles-and-protocol-crates](ARC-roles-and-protocol-crates.md)). The discovery
solution's core knows no vendor. What it needs from SNMP beyond the protocol is not known to this
project yet. The principle of simplicity allows an abstraction only for a present need
([`AGENTS.md` §1](../../AGENTS.md#1-principles)).

## Decision

We will define a scenario as a source, a mapping, and a destination, and keep the scenario engine,
the device profiles, and the recorded walks in the domain until the discovery solution needs them.

**The parts of a scenario:**

1. The source must name the protocol, the request or subscription, and the interval.
2. The mapping must turn raw values into fields and must live in the domain.
3. The destination must name a metric, an inventory record type of the domain, or an event. Only
   the translation of [ARC-php-schema-in-shared-crate §2](ARC-php-schema-in-shared-crate.md) may
   map records to the tables of the PHP hub.
4. Poll collectors must run on the scheduler; push receivers must run continuously.
5. Scenario definitions must be data in the repository, validated at build time.

**Where they stay:**

6. The scenario engine, the device profiles, and `recorded_walk.rs` must stay in `imedge-domain`.
7. No protocol crate may hold a scenario, a device profile, or a mapping of raw values.
8. The test walks must stay beside the tests that read them, each directory with its notice.
9. The maintainer must decide an extraction in a new ADR once the discovery solution needs one of
   them.

**Out of scope:**

- which techniques follow SNMP; the specification's *Strategy* names their order;
- a reader of recorded walks or a test agent for the SNMP protocol crate's own tests, which may
  stand as test code.

## Latitude

None.

## Alternatives considered

- **One code path per protocol.** It duplicates mappings and stores.
- **Extract the scenario engine and the profiles into a crate of their own.** The discovery
  solution could map SNMP to records by data. The records and the measurements are this
  project's, shaped by the PHP node. The vendor rules would enter a solution whose core knows no
  vendor. The cut of the domain would touch G-1 and its golden files.
- **Extract the recorded walks and their reader as shared test data.** Both projects could test
  against the same devices. The reader yields the domain's `RawValue`, so it would need types of
  its own. The Datadog excerpts would carry their licence into the other project. A copy of the
  files serves until a second consumer exists.
- **Extract the reader alone into the SNMP protocol crate.** About 100 lines of parsing, which the
  protocol crate's tests could use. Nothing needs it today.

## Sources / Prior art

- [Target architecture, section 10](../reference/de/zielarchitektur.md).
- `crates/imedge-domain/src/` and `crates/imedge-domain/tests/`, `scenarios/`, `profiles/`, and
  their `NOTICE.md` files.

## Consequences

- Positive: a new technique is one adapter and its scenarios.
- Positive: the protocol crates change nothing that G-1 holds.
- Negative / trade-offs: the SNMP scenarios of the PHP node are translated once.
- Negative / trade-offs: the discovery solution writes its own mapping of SNMP for now, or waits.
- Follow-ups: the needs of the discovery solution from SNMP beyond the protocol.

## Enforcement

Golden-file tests replay recorded walks through the mapping and compare the result with each
scenario's golden file: for a scenario the PHP node runs, the PHP node's output, the inventory
side through the translation of the PHP hub's schema. They are
`crates/imedge-domain/tests/golden.rs` and `crates/imedge-php-schema/tests/golden.rs`, and they
cite this ADR with `Verifies:` (clauses 2 and 3).

The test `no_collector_crate_contains_mapping_logic` in `crates/imedge-node/tests/architecture.rs`,
with its test of the test `a_collector_that_maps_is_found`, fails when a collector crate contains
mapping logic (clause 2). The test `no_protocol_crate_holds_a_scenario_or_a_recorded_walk` of the
same file fails when a file named `scenario.rs`, `profile.rs`, or `recorded_walk.rs`, or a file
with the extension `.snmprec`, stands in a protocol crate (clauses 6 and 7). The test of
[ARC-roles-and-protocol-crates](ARC-roles-and-protocol-crates.md) that no protocol
crate depends on a crate of this workspace keeps the domain's types out of the protocol crates.
Each test cites this ADR with `Verifies:`.

Further tests of the scenarios, the profiles, the scheduler, and the collectors cite this ADR
with `Verifies:` (clauses 1 to 5):

- in the domain: `crates/imedge-domain/src/scenario.rs`,
  `crates/imedge-domain/src/scenario/mapping.rs`, `crates/imedge-domain/src/schedule.rs`,
  `crates/imedge-domain/tests/captured.rs`, `crates/imedge-domain/tests/definitions.rs`,
  `crates/imedge-domain/tests/mib_scenarios.rs`, `crates/imedge-domain/tests/profiles.rs`,
  `crates/imedge-domain/tests/routing.rs`, and `crates/imedge-domain/tests/scheduler.rs`;
- in the application crate: `crates/imedge-app/src/collect.rs`, `crates/imedge-app/src/plan.rs`,
  `crates/imedge-app/src/snmp_collect.rs`, and `crates/imedge-app/src/targets.rs`;
- in the adapters and the edge: `crates/imedge-adapter-icmp/tests/icmp.rs`,
  `crates/imedge-adapter-snmp/tests/routing.rs`, `crates/imedge-adapter-tcp/tests/php_parity.rs`,
  `crates/imedge-node/src/config.rs`, and `crates/imedge-node/tests/scenarios.rs`.

**Not mechanically decidable:** clauses 8 and 9. The review of a change to the test data holds
clause 8; clause 9 waits for the discovery solution.
