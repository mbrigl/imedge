# Ticket: Translate all SNMP scenarios into data with golden files

## What to build

A developer adds or fixes an SNMP scenario without reading PHP. The 25 scenarios of `scenarios.json`
and the five that exist only as PHP classes (BGP4v2, Cisco VRF, Cisco sensors, CPU of older Cisco
devices, ipAddrTable) become scenario data. Conversions and lookup maps of the PHP node move into
the mapping of the domain. Destinations keep the tables, columns, and metrics of today.

## Acceptance criteria

- [ ] Given each recorded walk, when it is replayed through the mapping, then the inventory rows and
      measurements equal the golden file taken from the PHP node.
- [ ] Given a scenario definition with an error, when the workspace builds, then the build fails
      naming the scenario.
- [ ] Given the SNMP collector crate, when its code is searched, then it holds no mapping logic.

## Read first

- Touches: `crates/imedge-domain/`, `scenarios/`, `crates/imedge-domain/tests/golden/`
- [ARC-protocol-neutral-scenarios](../../adr/ARC-protocol-neutral-scenarios.md).
- Glossary: **Scenario**, **Mapping**, **Recorded walk**, **Inventory record**.

## Blocked by

- docs/plan/rust-migration/02-baseline.md
- docs/plan/rust-migration/09-snmp-collector.md

## Mode

with the human: the five scenarios that exist only in PHP need judgement on behaviour the PHP code
leaves implicit.
