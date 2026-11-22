# Ticket: Read BGP peers with IPv6 and 4-byte AS, and VRFs, across vendor MIBs

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

An operator sees the BGP peers and VRFs of routers from different vendors in one form. BGP4v2 and
Cisco VRF occur in the field, the maintainer confirmed on 2026-11-22. The PHP node has them only as
PHP classes, which may not be read while the upstream licence is unsettled. The scenario ticket
left them out because no single public MIB settles them.

The session defines four record types of the domain:

| Record type | Content |
| --- | --- |
| BGP peer | device, routing instance, and remote address as key; IPv4 and IPv6; remote AS as a 4-byte number, flagged when a device reports 23456; state, uptime, local address, and the source MIB |
| BGP peer address family | per AFI and SAFI: prefixes received, accepted, rejected, active, and advertised, each marked gauge or counter, with the AFI normalised |
| VRF | name, raw id, route distinguisher, status, SNMP context, source |
| VRF interface | VRF and ifIndex |

The session writes one scenario per vendor MIB that maps into these records, each with a probe:

**BGP:**
- RFC 4273 BGP4-MIB as the fallback: IPv4 only, 2-byte AS;
- CISCO-BGP4-MIB: `cbgpPeer2Table` for IPv6 and 4-byte AS, and `cbgpPeer3Table` for VRF peers on
  NX-OS 9.3(5) and later;
- Juniper BGP4-V2-MIB-JUNIPER (`jnxBgpM2`): a five-part index, prefix counters joined through the
  peer index, and the AFI in address-type coding;
- ARISTA-BGP4V2-MIB;
- the draft-ietf-idr-bgp4-mibv2 structure as FRR and VyOS expose it under `1.3.6.1.3.5.1`: no length
  octet before the address, and no prefix counters;
- Huawei, which carries the VRF name as a column.

**VRF:**
- MPLS-L3VPN-STD-MIB (RFC 4382), indexed by VRF name;
- CISCO-VRF-MIB;
- CISCO-CONTEXT-MAPPING-MIB to map an SNMP context to a VRF.

**What the engine needs:**
- index decoders for an address with and without a length octet, for name-string indexes, and for
  multi-part indexes;
- joins across tables;
- a column-to-row pivot;
- a fan-out over SNMP contexts per target: Cisco SNMPv3 contexts, Juniper `instance@community`,
  FortiGate VDOM suffixes.

**Which tables the PHP node reads.** The session learns which OIDs the PHP node's BGP4v2 and VRF
classes read by running the PHP node against walks in the simulator and logging its requests. That
is observed behaviour, not reading its code. Where the PHP node writes these records, golden files
from its output prove equality. Where the PHP hub's schema has no table for a record type, the
PHP-hub adapter withholds it, as the central schema ticket says. Its prefix counters still reach
the metric store as measurements.

**Testing without devices.** The maintainer has no test devices yet (2026-11-22). The session tests
with:
- synthetic walks built from each MIB;
- BSD-licensed DataDog walks, which include Arista BGP4v2 and Huawei BGP rows;
- live FRR or VyOS containers in the Dev Container. Two instances form BGP sessions, including in a
  VRF, and are read over SNMP.

LibreNMS walks are GPL-licensed and stay out of the repository.

**What a real device must confirm.** The hand-off lists each point:
- cbgpPeer3 and the v2c context syntax on IOS-XE 17;
- the interface-to-VRF data on NX-OS, for which no MIB was found;
- how Arista maps a BGP instance to a VRF;
- the current jnxBgpM2 coverage on Junos;
- FRR's behaviour with non-default VRFs;
- the FortiOS 7.2 index format.

The ticket for real device walks takes them up.

## Acceptance criteria

- [ ] Given a walk per vendor MIB, when it is replayed, then the BGP peers and their address
      families come out as the same record types with normalised AFI and 4-byte AS.
- [ ] Given two FRR containers with a BGP session in the default VRF and one in another VRF, when
      the node polls them over SNMP, then it reports both peers with their VRF.
- [ ] Given a device that serves VRF data through SNMP contexts, when the node polls it, then it
      reads each context and maps the rows to the right VRF.
- [ ] Given the PHP node run against the same walks, when its requests are logged, then the
      hand-off names the tables its BGP4v2 and VRF classes read. Where it writes records, the Rust
      records equal its golden files through the PHP-hub adapter.
- [ ] Given a record type without a table in the PHP hub's schema, when the adapter translates it,
      then it is withheld, and its counters still reach the metric store.

## Read first

- Touches: `scenarios/`, `crates/imedge-domain/`, `crates/imedge-app/`,
  `crates/imedge-adapter-snmp/`, `crates/imedge-adapter-php-hub/`, `profiles/`,
  `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- [ARC-protocol-neutral-scenarios](../../adr/ARC-protocol-neutral-scenarios.md),
  [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md).
- `docs/backlog/snmp-scenarios-left-out.md`.
- The device profiles of the profile ticket.

## Blocked by

- docs/plan/rust-migration/26-device-profiles.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md). Stop
before copying a GPL-licensed walk or reading an upstream PHP class while the licence is unsettled.
Changes to the PHP-hub adapter stand in commits of their own.
