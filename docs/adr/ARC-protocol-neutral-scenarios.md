# ARC-protocol-neutral-scenarios: Scenarios separate source, mapping, and destination

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** scenarios, collectors, and the mapping in the domain

## Context

Today's scenarios are SNMP-specific. Further techniques, such as gNMI, syslog, Redfish, and
flows, are planned. Interface counters from SNMP and gNMI belong in the same metrics.

## Decision

We will define a scenario as a source, a mapping, and a destination, and keep the mapping in the
domain.

1. The source names the protocol, the request or subscription, and the interval.
2. The mapping turns raw values into fields and lives in the domain.
3. The destination names a metric, an inventory record type of the domain, or an event; only
   the adapter of [ARC-php-hub-rows-in-adapter](ARC-php-hub-rows-in-adapter.md) maps
   records to the tables of the PHP hub.
4. Poll collectors run on the scheduler; push receivers run continuously.
5. Scenario definitions are data in the repository, validated at build time.

**Out of scope:** which techniques follow SNMP; the order is set when the work needs it.

## Latitude

None.

## Alternatives considered

- **One code path per protocol** — duplicates mappings and stores.

## Sources / Prior art

- [Target architecture, section 10](../reference/de/zielarchitektur.md)

## Consequences

- Positive: a new technique is one adapter and its scenarios.
- Negative / trade-offs: the SNMP scenarios are translated once.
- Follow-ups: the order of further techniques.

## Enforcement

Golden-file tests replay recorded walks through the mapping and, through the PHP-hub adapter,
compare with the PHP output. A test
asserts that no collector crate contains mapping logic.
