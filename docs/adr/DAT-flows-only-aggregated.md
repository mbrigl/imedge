# DAT-flows-only-aggregated: Flows are kept only as aggregated measurements

- **Status:** 🟢 accepted
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** flow collectors and flow data

## Context

NetFlow, IPFIX, and sFlow deliver very many records. Traffic analysis is a non-goal of the
specification, which names no storage of raw flow records; tools such as ntopng cover it. The
specification reduces flows to measurements on the edge node. Its strategy places aggregated
flows among the collection techniques after the migration.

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
while no flow receiver exists. The tests in `crates/imedge-node/tests/architecture.rs` cite this
ADR with `Verifies:`: `no_crate_of_the_workspace_depends_on_a_crate_of_flow_records`, and
`a_crate_of_flow_records_reached_through_another_fails` and
`a_member_named_as_a_crate_of_flow_records_fails`, which show that the check finds such a crate.

The work that builds the flow receiver adds a test that it writes measurements and persists no
record, and that test cites this ADR.
