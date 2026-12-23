# SEC-collectors-only-read: Collectors only read from monitored devices, and the clauses of operational technology wait for an OT collector

- **Status:** 🟢 accepted
- **Date:** 2026-11-28
- **Deciders:** Project maintainer
- **Applies to:** every collector that talks to a monitored device

## Context

The specification forbids write operations to monitored devices. Operational technology reacts
badly to unexpected load and writes.

The node has no collector of operational technology. No target carries a mark of operational
technology, and no operator releases one. Clauses 2 and 3 bind the first such collector. No test
can check them before it exists.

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
- **An *Enforcement* that names a test that an unreleased target of operational technology is not
  queried** — no such test exists, and none can before a collector of operational technology. A
  reader would take clauses 2 and 3 as checked, and the traceability check would pass only on the
  tests of clause 1.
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
  - `the_port_sends_no_set_on_any_call` and `the_sweep_of_discovery_sends_no_set` of
    `crates/imedge-adapter-snmp/tests/read_only.rs`;
  - `a_device_that_answers_a_sweep_is_handed_on_with_its_bindings` and
    `a_sweep_hands_on_only_the_response_to_its_own_request` of
    `crates/imedge-adapter-snmp/tests/discovery.rs`;
  - `the_collector_connects_and_closes_without_sending_a_byte` of
    `crates/imedge-adapter-tcp/tests/php_parity.rs`, the PHP parity test of the TCP adapter;
  - `the_pinger_sends_only_echo_requests` of `crates/proto-icmp/src/packet.rs`;
  - `a_device_is_asked_only_at_a_known_target_with_its_own_credential` and
    `a_target_is_walked_and_run_by_its_uuid_and_a_run_is_bounded` of
    `crates/imedge-app/src/snmp_management.rs`.
- Clippy refuses each call of async-snmp that writes to a device or sends a notification
  (`disallowed-methods` of `clippy.toml`). `scripts/check-build.sh` names such a call with the
  key `build/device:write`, and its self-test `scripts/test-check-build.sh` holds that.

**Not yet enforced:** clauses 2 and 3. The node has no collector of operational technology yet.
The first one must ship the tests of both clauses.
