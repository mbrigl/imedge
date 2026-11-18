# Ticket: Collect TCP and ICMP results through the scenario model

## What to build

An operator configures TCP and ICMP scenarios and gets measurements and events from a Rust node.
This is the tracer bullet of the scenario model: the domain gets scenarios with source, mapping,
and destination, a scheduler with slots, and the path from a poll collector through the mapping to
measurements and events. TCP behaves as the PHP `tcp-feature`; ICMP uses one socket for many
targets without root where the kernel allows it. Measurements go to an in-memory metric store until
the metric store ticket.

## Acceptance criteria

- [ ] Given a list of addresses and ports, when the TCP scenario runs on both nodes, then the Rust
      results equal the PHP results.
- [ ] Given a target in the local network, when the ICMP scenario runs, then the median latency
      differs from the system ping by less than 1 millisecond.
- [ ] Given 10,000 ICMP targets, when the scenario runs, then all are polled through one socket
      without error.

## Read first

- Touches: `crates/imedge-domain/`, `crates/imedge-app/`, `crates/imedge-adapter-tcp/`,
  `crates/imedge-adapter-icmp/`
- [ARC-protocol-neutral-scenarios](../../adr/ARC-protocol-neutral-scenarios.md),
  [SEC-device-access-read-only](../../adr/SEC-device-access-read-only.md).
- Glossary: **Scenario**, **Source**, **Mapping**, **Collector**, **Measurement**.

## Blocked by

- docs/plan/rust-migration/05-workspace-and-gates.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); it lays
down the scenario model, which the review weighs for every later collector.
