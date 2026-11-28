# SEC-collectors-only-read: Collectors only read from monitored devices, and the clauses of operational technology wait for its first collector

- **Status:** 🟡 proposed
- **Date:** 2026-11-28
- **Deciders:** Project maintainer
- **Applies to:** every collector that talks to a monitored device
- **Supersedes:** [SEC-device-access-read-only](SEC-device-access-read-only.md)

## Context

The specification forbids write operations to monitored devices. Operational technology reacts
badly to unexpected load and writes.

[SEC-device-access-read-only](SEC-device-access-read-only.md) decides this in three clauses. Its
*Enforcement* names a test that an unreleased operational technology target is not queried. No
such test exists, and none can exist yet: the node has no collector of operational technology, no
target carries a mark of operational technology, and no operator releases one. Nothing enforces
the rate cap of its clause 2 either. The whole-branch review of the documents of 2026-11-27 found
that the *Enforcement* claims what nothing checks
(`check-traceability` passes only because other tests cite the ADR for clause 1).

This ADR keeps the decision word for word. It restates the *Enforcement* so that it names what
holds clause 1 today and says that clauses 2 and 3 are not yet enforced.

## Decision

We will offer no write operation in any collector.

1. No collector sends SNMP set, Modbus write, OPC UA write, or OPC UA method calls.
2. Each collector of operational technology enforces a configured maximum request rate per device.
3. A target marked as operational technology is queried only after an operator released it.

**Out of scope:** the configuration format of the release.

## Latitude

None.

## Alternatives considered

- **Write support behind a flag** — one flag away from a forbidden action.
- **Keep the *Enforcement* of SEC-device-access-read-only** — it names a test that does not
  exist, so a reader takes clauses 2 and 3 as checked.
- **Drop clauses 2 and 3 until an OT collector exists** — the duties hold for the first such
  collector, and a reader of the record has to find them before writing it.

## Sources / Prior art

- [Target architecture, section 10](../reference/de/zielarchitektur.md)

## Consequences

- Positive: no command reaches a device by mistake. The record says what is checked and what is
  not.
- Negative / trade-offs: configuration of devices stays with other tools.
- Follow-ups: the first collector of operational technology brings the mark of a target, the
  release by an operator, the rate cap per device, and the tests of clauses 2 and 3.

## Enforcement

- A test per collector asserts that it sends no write operation. These tests cite this ADR with
  `Verifies:`:
  - `tests/read_only.rs` and `tests/discovery.rs` of the SNMP adapter;
  - the PHP parity test of the TCP adapter;
  - the unit tests of the ICMP adapter.
- Clippy refuses each call of async-snmp that writes to a device or sends a notification
  (`disallowed-methods` of `clippy.toml`). The build script names such a call with the key
  `build/device:write`, and its self-test holds that.

**Not yet enforced:** clauses 2 and 3. The node has no collector of operational technology yet.
The first one must ship the tests of both clauses.
