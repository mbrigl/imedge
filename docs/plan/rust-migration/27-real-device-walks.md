# Ticket: Take real device walks into the tests, anonymised

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

A developer holds the scenarios and profiles to real devices. So far every walk is synthetic or
public. The maintainer has no captures yet (2026-11-22) and wants this kept in the plan, so this
ticket waits until captures exist.

The session builds a capture and anonymisation tool and a checklist:

- **Capture:** with snmpbulkwalk or the snmpsim recorder, one file per SNMP context. Large route
  and NLRI tables are left out.
- **Anonymisation:** consistent across a walk, including values embedded in OID indexes:
  - addresses and AS numbers mapped to documentation ranges (RFC 5737, RFC 3849, RFC 5398);
  - serial numbers, names, and locations replaced.
- **Fields that leak secrets** are dropped: `entLogicalCommunity` (it holds community strings),
  `hrSWRunParameters`, the NET-SNMP extend MIB, and fields with personal data.

Each anonymised walk becomes test data, with golden files from the Rust node and, where the PHP node
runs the scenario, from the PHP node. The points the BGP4v2 and VRF ticket and the profile ticket
left for a real device are checked against the walks, and the profiles change as data where the
devices differ.

## Acceptance criteria

- [ ] Given a captured walk, when the tool anonymises it, then no address, serial number, community,
      or name of the original remains, also not in an OID index, and the walk still replays.
- [ ] Given the checklist, when a capture is reviewed with it, then every field that can leak a
      secret is named and dropped.
- [ ] Given each anonymised walk, when it is replayed, then its profile and scenarios produce the
      records the golden file holds.
- [ ] Given the device checks the BGP4v2 and VRF ticket, the profile ticket, and the ticket of the
      standard MIB scenarios listed, when a walk of such a device exists, then each check is
      answered in the hand-off.
- [ ] Given two FRR containers, once podman or docker runs in the Dev Container, with a BGP
      session in the default VRF and one in another VRF, when the node polls them over SNMP,
      then it reports both peers with their VRF. The BGP4v2 and VRF ticket stood in for them with
      agents of async-snmp in process, which the maintainer accepted on 2026-11-22.

## Read first

- Touches: `tools/`, `crates/imedge-domain/tests/`, `profiles/`, `scenarios/`
- The hand-offs of the BGP4v2 and VRF ticket, of the profile ticket, and of the ticket of the
  standard MIB scenarios (LLDP, OSPF, BFD, UCD-SNMP, Cisco's memory pools), for the device
  checks; the `device_checks` of each profile under `profiles/` hold them all.

## Blocked by

- docs/plan/rust-migration/26-device-profiles.md

## Mode

with the human: the maintainer provides the captures and reviews the anonymisation before
anything enters the repository. The ticket waits until captures exist.
