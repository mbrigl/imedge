# DAT-flows-only-aggregated: Flows are kept only as aggregated measurements

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** flow collectors and flow data

## Context

NetFlow, IPFIX, and sFlow deliver very many records. Traffic analysis is a non-goal; tools such
as ntopng cover it. The decision of 18 November 2026 keeps flows aggregated only.

## Decision

We will reduce flows on the edge node to measurements and store no flow records.

1. A flow receiver aggregates records per interface and per minute.
2. The aggregation keeps the top talkers per interface and minute.
3. The aggregates enter the metric store as measurements.
4. No flow record is stored or forwarded.

**Out of scope:** the size of the top list, which configuration sets.

## Latitude

None.

## Alternatives considered

- **Raw flow records in a column store** — duplicates traffic analysis tools and adds a store.
- **ntopng as a source** — possible later as a collector.

## Sources / Prior art

- [Target architecture, section 10](../reference/de/zielarchitektur.md)

## Consequences

- Positive: no new store; flows add who talks to whom to SNMP counters.
- Negative / trade-offs: no forensic detail.
- Follow-ups: none.

## Enforcement

A structural test asserts that no crate of the workspace depends on a crate of flow records, a pin
while no flow receiver exists. The work that builds the flow receiver adds a test that it writes
measurements and persists no record, and that test cites this ADR.
