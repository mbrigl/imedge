# Ticket: The hub optionally exports its measurements to ClickHouse

## What to build

The optional part of the Icinga ingest. An operator who sets the export receives every measurement
the hub's metric store takes, the Icinga performance data of
`docs/plan/hub/10-icinga-performance-data-into-rrd.md`, in a ClickHouse table as well. The export
writes in batches over HTTP and holds a bounded queue while ClickHouse is unreachable. Without the
setting, the hub opens no connection to ClickHouse.

The export is a sink beside the metric store. It must not slow the RRD path: a full queue drops the
oldest batch for the export and counts it, and the RRD files lose nothing.

The export is an outbound flow of measurements that no ADR decides. The session starts with
`propose-adr` for decision 2 of the spec's *ADR impact*: where measurements may leave the hub, the
table format, and the credentials of the export. No code is written before the maintainer has
reviewed it (NUC-decisions-are-proposed-then-accepted §4).

## Acceptance criteria

- [ ] Given the tests of this ticket that cite the ADR on the ClickHouse export (decision 2 of the
      spec's *ADR impact*) with `Verifies:`, when the change lands, then that ADR's status line
      reads accepted, carrying the maintainer's recorded acceptance of its review, and
      `scripts/check-traceability.sh` passes.
- [ ] Given the export set and a ClickHouse server in a rootless Podman container the test starts,
      when the hub takes performance data, then ClickHouse holds the same measurements with their
      timestamps, in the table format the accepted ADR names.
- [ ] Given ClickHouse unreachable for a minute, when it returns, then the export writes what its
      queue held, and the RRD files hold every measurement of that minute.
- [ ] Given a full queue, when more measurements arrive, then the export drops the oldest batch,
      counts it in the log, and the RRD files lose nothing.
- [ ] Given no export setting, when the hub runs, then it opens no connection to ClickHouse.
- [ ] Given the credentials of the export, when the logs of the hub are searched for them, then none
      is found.
- [ ] Given the build, when `cargo tree -i cc` runs, then the export adds no crate that compiles C.

## Read first

- Touches: `crates/imedge-adapter-clickhouse/` (new), `crates/imedge-hub/`, `crates/imedge-app/`,
  `deny.toml`, `docs/ARCHITECTURE.md`
- OPS-crates-chosen-per-port §6, SEC-no-system-libraries, OPS-rust-devcontainer-image,
  DAT-metrics-stay-local-sensor-excepted, the ADR on the export that this session proposes.
- Glossary: **Measurement**, **Metric store**.
- The seam: the export against ClickHouse in a rootless Podman container the test starts; the
  queue with a fake sink in the application crate.

## Blocked by

- docs/plan/hub/10-icinga-performance-data-into-rrd.md

## Mode

with the human: the session starts with the ADR on the outbound flow of measurements, which the
maintainer must review before any code is written.
