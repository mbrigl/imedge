# Ticket: Take real device walks into the tests, anonymised

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

A developer holds the scenarios and profiles to real devices. So far every walk is synthetic or
public. The maintainer has no captures yet (2026-11-22) and wants this kept in the plan, so this
ticket waits until captures exist.

Ticket 33 builds the capture and anonymisation tool, its checklist, one real capture of the Dev
Container's `snmpd`, FRR in the default VRF, and provisional answers to every profile's device
checks from public sources (split on 2026-11-25). This ticket keeps what needs real devices: the
maintainer captures them with ticket 33's command and reviews its report.

Each anonymised walk becomes test data, with golden files from the Rust node and, where the PHP node
runs the scenario, from the PHP node. The points the BGP4v2 and VRF ticket and the profile ticket
left for a real device are checked against the walks, and the profiles change as data where the
devices differ.

## Acceptance criteria

- [ ] Given each anonymised walk, when it is replayed, then its profile and scenarios produce the
      records the golden file holds.
- [ ] Given the device checks the BGP4v2 and VRF ticket, the profile ticket, and the ticket of the
      standard MIB scenarios listed, when a walk of such a device exists, then each check is
      answered in the hand-off, and ticket 33's provisional answer is confirmed or corrected.
- [ ] Given two FRR instances, once the Dev Container has `NET_ADMIN` or runs podman or docker,
      with a BGP session in the default VRF and one in another VRF, when the node polls them over
      SNMP, then it reports both peers with their VRF. The BGP4v2 and VRF ticket stood in for
      them with agents of async-snmp in process, which the maintainer accepted on 2026-11-22.

## Read first

- Warning: the hub plan supersedes ARC-php-hub-rows-in-adapter by `ARC-php-schema-in-shared-crate`
  and DAT-metrics-stay-local-sensor-excepted by `DAT-metrics-local-sensor-value-travels`
  ([`docs/plan/hub/spec.md`](../hub/spec.md), *ADR impact*, decisions 5 and 7). When those
  supersessions land on `main`, every `Verifies:` marker and citation of the old ADRs moves to the
  new ones. A test of this ticket that cites either old ADR moves with them: the branch rebases
  and cites the new ADR before it lands.
- Touches: `tools/`, `crates/imedge-domain/tests/`, `profiles/`, `scenarios/`
- The hand-offs of the BGP4v2 and VRF ticket, of the profile ticket, and of the ticket of the
  standard MIB scenarios (LLDP, OSPF, BFD, UCD-SNMP, Cisco's memory pools), for the device
  checks; the `device_checks` of each profile under `profiles/` hold them all.

## Blocked by

- docs/plan/rust-migration/33-walk-capture-and-anonymisation.md

## Mode

with the human: the maintainer provides the captures and reviews the anonymisation before
anything enters the repository. The ticket waits until captures exist.
