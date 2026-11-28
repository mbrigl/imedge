# SEC-device-access-read-only: Collectors only read from monitored devices

- **Status:** ⚪ superseded by [SEC-collectors-only-read](SEC-collectors-only-read.md)
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** every collector that talks to a monitored device

## Context

The specification forbids write operations to monitored devices. Operational technology reacts
badly to unexpected load and writes.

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

## Sources / Prior art

- [Target architecture, section 10](../reference/de/zielarchitektur.md)

## Consequences

- Positive: no command reaches a device by mistake.
- Negative / trade-offs: configuration of devices stays with other tools.
- Follow-ups: none.

## Enforcement

A test per collector asserts that its port exposes no write operation. A test asserts that an
unreleased operational technology target is not queried.
