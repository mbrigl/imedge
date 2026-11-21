# Ticket: Store measurements locally through rrdcached

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

An operator gets the RRD files of today from a Rust node, written faster. Collectors hand
measurements over a bounded channel to the metric store, which writes them to rrdcached in batches
by a client of the rrdcached protocol written in this project. Store management, the inventory of
RRD files, graphs through rrdtool, and the `rrd.*`, `metrics.*`, and `metricStore.*` methods of the
contract follow. Paths and locale of rrdtool are configuration.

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
- [ ] Given web-grapher, when it shows a graph of a Rust node, then it renders; screenshots are
      attached.

## Read first

- Touches: `crates/imedge-adapter-rrd/`, `crates/imedge-app/`, `crates/imedge-adapter-compat/`
- [DAT-metrics-stay-local](../../adr/DAT-metrics-stay-local.md).
- Glossary: **Metric store**, **Measurement**.

## Blocked by

- docs/plan/rust-migration/12-discovery-and-snmp-methods.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the RRD files against the PHP node.
