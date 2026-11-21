# Ticket: Store measurements locally through rrdcached

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

An operator gets the RRD files of today from a Rust node, written faster. Collectors hand
measurements over a bounded channel to the metric store, which writes them to rrdcached in batches
by a client of the rrdcached protocol written in this project. Store management, the inventory of
RRD files, graphs through rrdtool, and the `rrd.*`, `metrics.*`, and `metricStore.*` methods of the
contract follow. Paths and locale of rrdtool are configuration.

The ticket follows the tracer bullet to the PHP hub and comes before the other tickets that serve
the PHP hub, by the maintainer's decision of
2026-11-21. Where the compat RPC adapter does not exist yet, the session creates
`crates/imedge-adapter-compat/` with the local socket and the `rrd.*`, `metrics.*`, and
`metricStore.*` methods; the ticket that shows a Rust node in Icinga Web 2 adds the `node.*`
methods later. The check with web-grapher moved to the edge shadow and rollout ticket, since it
needs the node registered at the hub.

## Acceptance criteria

- [ ] Given the same sequence of measurements, when both nodes store it, then `rrdtool fetch`
      returns the same values from both files.
- [ ] Given the compatibility suite, when the `rrd.*`, `metrics.*`, and `metricStore.*` cases run,
      then they pass.
- [ ] Given the benchmark, when it saturates the node, then stored measurements per second reach at
      least the baseline, and the report names the limiting resource.
      The comparison uses the same harness rules and holds end-to-end latency as informative,
      by the maintainer's decision of 2026-11-21.
- [ ] Given a full channel, when more measurements arrive, then they are dropped and counted, and
      the collector is not blocked.

## Read first

- Touches: `crates/imedge-adapter-rrd/`, `crates/imedge-app/`, `crates/imedge-adapter-compat/`
- [DAT-metrics-stay-local](../../adr/DAT-metrics-stay-local.md).
- Glossary: **Metric store**, **Measurement**.

## Blocked by

- docs/plan/rust-migration/03-compat-contract.md
- docs/plan/rust-migration/10-snmp-scenarios.md
- docs/plan/rust-migration/24-hub-link-tracer-bullet.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the RRD files against the PHP node.
