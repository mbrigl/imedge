# ARC-scenarios-stay-in-domain: The scenario engine and the recorded walks stay in the domain until a second consumer needs them

- **Status:** 🟡 proposed
- **Date:** 2026-12-22
- **Deciders:** Project maintainer
- **Applies to:** `crates/imedge-domain/src/scenario.rs`, `crates/imedge-domain/src/scenario/`, `crates/imedge-domain/src/profile.rs`, `crates/imedge-domain/src/profile/`, `crates/imedge-domain/src/recorded_walk.rs`, `scenarios/`, `profiles/`, and the walks under `crates/imedge-domain/tests/`

## Context

The maintainer asked whether the scenario engine and the recorded walks are worth extracting.
At `ee33bbdd`:

- The scenario engine is `scenario.rs`, `scenario/definition.rs`, and `scenario/mapping.rs` of
  `imedge-domain`, about 2,250 lines, with the device profiles of `profile.rs` and
  `profile/definition.rs`, about 830 lines. It reads 68 scenario definitions under `scenarios/`
  and the profiles under `profiles/`.
- Its output are the inventory records and the measurements of this project, held to the PHP
  node by G-1. `scenario.rs`, `schedule.rs`, and `discovery.rs` of the domain mirror the PHP
  project (`Mirrors im-edge/...` markers).
- The profiles carry vendor rules: Cisco, Fortinet, Juniper, Huawei, and others, and the context
  rules of `ContextRule` and `UserRule`.
- `recorded_walk.rs` reads the snmprec format of snmpsim into the domain's `RawValue`. The walks
  under `tests/` are synthetic devices, captured devices, and excerpts of Datadog's
  `integrations-core` under the BSD 3-Clause licence, each directory with its notice.
- The discovery solution's core knows no vendor. What it needs from SNMP beyond the protocol is
  not known to this project yet.

The principle of simplicity allows an abstraction only for a present need
([`AGENTS.md` §1](../../AGENTS.md#1-principles)).

## Decision

We will keep the scenario engine, the device profiles, and the recorded walks in the domain
until the discovery solution needs them.

1. The scenario engine, the device profiles, and `recorded_walk.rs` must stay in
   `imedge-domain`.
2. No protocol crate may hold a scenario, a device profile, or a mapping of raw values.
3. The test walks must stay beside the tests that read them, each directory with its notice.
4. The maintainer must decide an extraction in a new ADR once the discovery solution needs one
   of them.

**Out of scope:** a reader of recorded walks or a test agent for the SNMP protocol crate's own
tests. The plan may add them as test code.

## Latitude

None.

## Alternatives considered

- **Extract the scenario engine and the profiles into a crate of their own.** The discovery
  solution could map SNMP to records by data. The records and the measurements are this
  project's, shaped by the PHP node. The vendor rules would enter a solution whose core knows no
  vendor. The cut of the domain would touch G-1 and its golden files.
- **Extract the recorded walks and their reader as shared test data.** Both projects could test
  against the same devices. The reader yields the domain's `RawValue`, so it would need types of
  its own. The Datadog excerpts would carry their licence into the other project. A copy of the
  files serves until a second consumer exists.
- **Extract the reader alone into the SNMP protocol crate.** About 100 lines of parsing, which the
  protocol crate's tests could use. It is not needed for the extraction, which adds no features.

## Sources / Prior art

- `crates/imedge-domain/src/` and `crates/imedge-domain/tests/`, `scenarios/`, `profiles/`, and
  their `NOTICE.md` files at `ee33bbdd`.
- [ARC-protocol-neutral-scenarios](ARC-protocol-neutral-scenarios.md), which keeps the mapping in
  the domain.

## Consequences

- Positive: the extraction of the protocols changes nothing that G-1 holds.
- Negative / trade-offs: the discovery solution writes its own mapping of SNMP for now, or waits.
- Follow-ups: the needs of the discovery solution from SNMP beyond the protocol.

## Enforcement

The test of [ARC-protocol-crates-beside-the-core](ARC-protocol-crates-beside-the-core.md) that no
protocol crate depends on a crate of this workspace keeps the domain's types out of the protocol
crates. A test in `crates/imedge-node/tests/architecture.rs` fails when a file named
`scenario.rs`, `profile.rs`, or `recorded_walk.rs`, or a file with the extension `.snmprec`, stands
in a protocol crate (clauses 1 and 2). It cites this ADR with `Verifies:`.

**Not mechanically decidable:** clauses 3 and 4. The review of a change to the test data holds
clause 3; clause 4 waits for the discovery solution.
