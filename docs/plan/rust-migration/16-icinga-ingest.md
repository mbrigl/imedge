# Ticket: Store Icinga performance data on the hub

## What to build

Step 2 of the migration: the hub, after every edge node runs Rust.

An operator keeps the Icinga performance data in RRD files on a Rust hub, as the PHP metrics feature
does. A receiver reads the performance data spool, another follows the event stream of the Icinga
API; both write to a metric store of the hub. An optional export
writes the measurements to ClickHouse as well.

## Acceptance criteria

- [ ] Given the same performance data, when both hubs process it, then the RRD files hold the same
      values.
- [ ] Given the Icinga API restarting, when the receiver reconnects, then the spool processing loses
      nothing.

## Read first

- Touches: `crates/imedge-adapter-icinga/`, `crates/imedge-app/`
- [DAT-metrics-stay-local-sensor-excepted](../../adr/DAT-metrics-stay-local-sensor-excepted.md).
- The metric store of the metric store ticket: the sink to reuse.

## Blocked by

- docs/plan/rust-migration/13-metric-store.md
- docs/plan/rust-migration/21-edge-shadow-and-rollout.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
export is tested against a ClickHouse server inside the Dev Container.
