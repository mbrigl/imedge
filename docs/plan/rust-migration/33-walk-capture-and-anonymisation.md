# Ticket: Build the capture and anonymisation of device walks before any capture exists

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

The maintainer split ticket 27 on 2026-11-25: everything that needs no capture of a real device
is done now, unattended, so that a capture later costs the maintainer one command and a review,
and an agent one replay per device family.

The session builds:

- **Capture:** one command per device that walks it with snmpbulkwalk, one file per SNMP context
  (SNMPv3 contexts listed by the profile's context rules), leaving out large route and NLRI
  tables, and writes snmprec files the simulator replays.
- **Anonymisation:** consistent across a walk, including values embedded in OID indexes:
  - IPv4 and IPv6 addresses and AS numbers mapped to documentation ranges (RFC 5737, RFC 3849,
    RFC 5398), the same original always to the same replacement;
  - serial numbers, names, locations, contacts, and descriptions replaced.
- **Checklist and automatic drop** of fields that leak secrets: `entLogicalCommunity`,
  `hrSWRunParameters`, the NET-SNMP extend MIB, and fields with personal data. The tool drops
  them and reports what it dropped, so the maintainer's review reads a short report.
- **One real capture end to end:** a net-snmp `snmpd` installed in the Dev Container is a real
  agent of the `linux-net-snmp` family. Its walk goes through capture, anonymisation, replay,
  a golden file of the Rust node, and the answers to that profile's `device_checks`.
- **FRR in the default VRF:** two FRR `bgpd` instances on loopback addresses (127.0.0.x, own
  ports, no containers, since the Dev Container lacks `NET_ADMIN`), with a BGP session between
  them, polled by the node over SNMP (FRR's AgentX into `snmpd`).
- **Provisional answers:** each profile's `device_checks` answered from public sources (vendor
  MIBs, vendor documentation, public walks such as the Datadog ones ticket 29 used), each answer
  marked provisional and naming its source, so that ticket 27 knows what a capture still has to
  confirm.

Nothing third-party that is not already allowed enters the repository; downloaded MIBs or walks
stay under `.scratch/` unless their licence allows them in and the source is recorded.

## Acceptance criteria

- [ ] Given a captured walk, when the tool anonymises it, then no address, AS number, serial
      number, community, or name of the original remains, also not in an OID index, and the walk
      still replays with the same table structure.
- [ ] Given the same original value in two places of a walk, also once as an index, when it is
      anonymised, then both get the same replacement.
- [ ] Given a walk holding each field of the checklist, when the tool runs, then each is dropped
      and named in its report.
- [ ] Given the `snmpd` of the Dev Container, when it is captured, anonymised, and replayed, then
      the `linux-net-snmp` profile yields the records its golden file holds, and its
      `device_checks` are answered in the hand-off.
- [ ] Given two FRR instances with a BGP session in the default VRF, when the node polls them over
      SNMP, then it reports both peers.
- [ ] Given each profile under `profiles/`, when the hand-off is read, then each `device_check`
      has a provisional answer with its source, or says that no public source answers it.
- [ ] Given the capture command, when the README or the tool's help is read, then the maintainer
      can capture and review one device from it alone.

## Read first

- Touches: `tools/`, `crates/imedge-domain/tests/`, `profiles/`, `scenarios/`, `README.md`
- Ticket 27 (`27-real-device-walks.md`), which keeps the captures of real devices.
- The `device_checks` of each profile under `profiles/`, and the snmprec test data under
  `crates/imedge-domain/tests/`.

## Blocked by

- docs/plan/rust-migration/26-device-profiles.md

## Mode

unattended; the maintainer split it from ticket 27 on 2026-11-25. Stop where a criterion needs
`NET_ADMIN`, KVM, or a real device, and leave that to ticket 27.
