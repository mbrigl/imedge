# Ticket: The hub stores Icinga performance data in RRD files as the metrics feature does

## What to build

An operator keeps the performance data of Icinga 2 in RRD files on the Rust hub, as the PHP metrics
feature keeps them, so that the graphs go on. A receiver reads the performance data spool that
Icinga 2 writes, and another follows the event stream of the Icinga API. Both write to a metric
store of the hub through the shared RRD adapter. Once the hub has switched, they write into the
files the PHP hub created; in shadow operation they write files of the Rust hub's own
(`docs/plan/hub/21-shadow-operation-of-the-hubs.md`). REST reads the
measurements and graphs of the hub's own metric store for a token of the target's tenant, as
`docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md` reads those of an edge node, with
the same special operation of measurements. These reads fill the rows of the coverage table that
`docs/plan/hub/06-rest-tokens-nodes-and-inventory.md` assigned to this ticket, the module's reads
of the hub's own metric store.

Nothing describes or pins the PHP behaviour yet. The session first describes, from
`metrics-feature` at the analysed commit, how it reads the spool and the event stream, and how it
names files and data sources. It writes that description beside the other descriptions of the PHP
hub, with the source named as `docs/CONVENTIONS.md` says. It then records golden RRD files from the
PHP metrics feature for a fixed set of performance data.

A check's measurements take their target, and so their tenant, from the host of the check. This
ticket decides how the hub matches an Icinga host to a target, and records the match in the
architecture overview. A host that matches no target keeps its measurements. Their RRD files never
had a target as their parent, so they belong to the default tenant, by the maintainer's decision of
2026-12-01, and REST serves them to a token of the default tenant alone. That decision covers only
a file that never had a target. A file whose host matched a target of another tenant keeps that
tenant when the target is deleted or the match stops matching, and the default tenant never
reaches it ([API-versioned-rest-management §14](../../adr/API-versioned-rest-management.md)):

- the hub records the tenant of each RRD file its receivers create when they first write it: the
  tenant of the matched target at that time, or the default tenant for a host that matches none.
  It keeps that tenant afterwards, and the special operation of measurements reaches the file by
  it. The record is a column of the hub's own schema, added by a migration;
- a file the PHP hub created has no recorded tenant when the receivers first write it, unless the
  import of `docs/plan/hub/20-import-a-php-hub-into-sqlite.md` recorded one. The receivers then
  record the tenant of the matched target. For a host that matches no target, they record the
  default tenant only where the hub shows that the file never had a target, and no tenant
  otherwise. No token reaches a file without a recorded tenant. This ticket decides how the hub
  shows it, for example from the subject the PHP metrics feature gives a host that is no target,
  and records the way in the architecture overview; the import uses the same way.
`docs/plan/hub/13-traps-forwarded-to-icinga-and-rest.md` reuses the match the other way, from a
trap's target to its host.

The Icinga API client of this ticket is the one
`docs/plan/hub/13-traps-forwarded-to-icinga-and-rest.md` sends traps with. The ClickHouse export is
`docs/plan/hub/11-clickhouse-export.md`. The contract cases that name a metric store of the hub
return on the hub's local socket with `docs/plan/hub/19-icinga-web-2-through-the-hub.md`.

## Acceptance criteria

- [ ] Given the same performance data, when the PHP metrics feature and the Rust hub each process
      it, then the RRD files hold the same values, as `rrdtool fetch` reads them.
- [ ] Given RRD files the PHP hub created, when the Rust hub writes the next performance data of the
      same check, then it writes into those files.
- [ ] Given the Icinga API restarting, when the receiver reconnects, then the spool processing loses
      nothing, and no event of the stream is written twice.
- [ ] Given a spool file the receiver cannot parse, when it reads it, then it moves the file aside,
      logs its name, and reads on.
- [ ] Given the hub's metric store, when a measurement is written, then it reaches no hub link and
      no peer link (DAT-metrics-stay-local-sensor-excepted).
- [ ] Given an Icinga host that matches a target and one that matches none, when their checks
      deliver performance data, then the first one's measurements carry that target and its tenant,
      and REST serves the second one's to a token of the default tenant and to no token of another
      tenant.
- [ ] Given an Icinga host that matched a target of tenant A, when the target is deleted or the
      match stops matching, then a token of the default tenant reads none of its measurements, and
      a token of tenant A still reads them.
- [ ] Given two RRD files the PHP metrics feature created without a recorded tenant, one for an
      Icinga host that never matched a target and one for a host whose target of tenant A was
      deleted, when the receivers first write each, then a token of the default tenant reads the
      first one's measurements, and no token reads the second one's.
- [ ] Given Icinga 2 in a rootless Podman container that the tests start, when it runs checks, then
      the spool receiver and the receiver of the event stream write their performance data into the
      hub's metric store.
- [ ] Given a check's measurements in the hub's metric store, when a token of the tenant reads them
      and their graph over REST, then it receives the stored values and the rendered image, and a
      token of another tenant is refused.
- [ ] Given the coverage table, when its test runs, then each row assigned to this ticket, a read
      of the hub's own metric store by the module, names the special operation of measurements.

## Read first

- Touches: `crates/imedge-adapter-icinga/` (new), `crates/imedge-hub/`, `crates/imedge-app/`,
  `crates/imedge-adapter-rrd/`, the SQLite adapter's crate (the recorded tenant of a file),
  `crates/imedge-adapter-rest/`, `crates/imedge-contract-tests/` (the coverage table),
  `schema/php-hub/` (the new description), `bench/` (the recording of golden files),
  `THIRD-PARTY-NOTICES.md`, `docs/ARCHITECTURE.md`
- DAT-metrics-stay-local-sensor-excepted, ARC-roles-by-composition §2,
  OPS-crates-chosen-per-port §5 and §6, API-versioned-rest-management.
- `docs/CONVENTIONS.md`, *What rests on upstream code names its source*.
- Glossary: **Metric store**, **Measurement**, **Golden file**.
- The golden path: the metric store of the edge node, `crates/imedge-adapter-rrd`, and its golden
  files written by `bench/rrd_golden.py`.
- The seam: the receivers against spool files and a test double of the Icinga API in unit tests;
  Icinga 2 in a rootless Podman container the tests start, for the integration criterion; the RRD
  adapter against rrdcached in the Dev Container; the REST adapter's tests.

## Blocked by

- docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- The golden RRD files of the PHP metrics feature decide the first criterion; tests decide the
  rest.
- The scope is a new adapter, its wiring in the hub, and one read of REST; a wrong result costs one
  revert of the ticket's commits on the `feat/` branch.
- It touches tenant isolation through REST, which that ADR's clause 8 lets run unattended; the
  review checks it against the threats of the specification. It decides no ADR and changes no
  specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a difference to the golden files. Equality with them proves it right.
- Stop when the hub cannot show for a file of the PHP hub without a target that it never had one:
  the session then records no tenant for such files, so that no token reaches them, and hands the
  case to the maintainer, with the number of such files in the golden set.
- Stop when the PHP metrics feature cannot run its spool receiver inside the Dev Container, when
  Icinga 2 does not run as a rootless Podman container the tests start, or when
  `scripts/check-all.sh` stays red three times for the same cause; then leave the state here and
  hand off.
