# Ticket: Neighbours, routing sessions, and memory from standard MIBs, tested on Datadog's walks

## What to build

The catalogue gains the data an operator misses most on devices that are not Cisco: who the
neighbours are, whether OSPF and BFD sessions are up, and how full the memory is. Each piece is a
scenario written from its public MIB and selected by the device profiles that answer it:

- **LLDP neighbours**, from lldpRemTable of LLDP-MIB (IEEE 802.1AB): the counterpart of
  `cdp-neighbours` for every vendor, by local port and neighbour. Fields at least the chassis and
  port identifiers with their subtypes, the system name, and the port description.
- **OSPF neighbours and interfaces**, from ospfNbrTable and ospfIfTable of OSPF-MIB (RFC 4750):
  the neighbour's router id, address, state, and events; the interface's address, area, state, and
  designated routers.
- **BFD sessions**, from bfdSessTable and bfdSessPerfTable of BFD-STD-MIB (RFC 7331): the
  destination, state, diagnostic, the negotiated intervals, and the control packets in and out.
- **Host memory and load of Net-SNMP agents**, from memory, laTable, and systemStats of
  UCD-SNMP-MIB (Net-SNMP): total, available, buffered, and cached memory, the 1, 5, and 15 minute
  load, and the raw processor counters.
- **Cisco memory**, from cempMemPoolTable of CISCO-ENHANCED-MEMPOOL-MIB, with ciscoMemoryPoolTable
  of CISCO-MEMORY-POOL-MIB as the variant for devices without it, chosen by a probe as
  `interface-traffic` and `interface-traffic-32` are. Today the Cisco profiles read only the
  processor.

The objects are read from the MIB texts, which are public; nothing is copied from Datadog's
profiles. Datadog's BSD-licensed walks of integrations-core at commit `c6cac33` are the test data
where they hold the tables, as excerpts beside the existing ones, with their licence and an
updated `NOTICE.md`:

| Table | Datadog walk with rows |
|---|---|
| lldpRemTable | `_generic-lldp`, `aos-lldp`, `cisco-cdp-lldp` |
| ospfNbrTable, ospfIfTable | `_generic-ospf` (one neighbour row also in `arista-switch`) |
| bfdSessTable | none: a synthetic walk from the MIB |
| UCD-SNMP memory, laTable, systemStats | `_generic-ucd`, `_generic-ucd-base`, `_generic-ucd-cpu-mem` |
| cempMemPoolTable | `cisco-nexus` |
| ciscoMemoryPoolTable | none: a synthetic walk from the MIB |

The profiles select the new scenarios where the family answers them: LLDP on the switch and router
families, OSPF and BFD on the router families, UCD on `linux-net-snmp`, Cisco memory on the three
Cisco profiles. A family for which no walk or public document shows support gets the scenario only
with a device check for ticket 27, as ticket 26 did.

None of this reaches the PHP hub: it has no table for these records, so the PHP-hub adapter
withholds them, as it does for `processor` and `ups_battery`. Measurements go to the node's metric
store; records wait for the central schema of step 2. `generic` does not change, so the
shadow comparison of ticket 21 is not affected.

## Acceptance criteria

- [ ] Given each Datadog excerpt of the table above, when the profile it classifies to, or the
      scenario directly, replays it, then each new scenario yields records or measurements whose
      instances follow the index of its MIB (LLDP: time mark, local port, remote index; OSPF
      neighbour: address and address-less index; BFD: session index).
- [ ] Given the synthetic walks of bfdSessTable and ciscoMemoryPoolTable, when the scenarios
      replay them, then they yield the values the walk holds, converted as the MIB states (units,
      enumerations as numbers, counters as counters).
- [ ] Given a Cisco walk with cempMemPoolTable and one with only ciscoMemoryPoolTable, when the
      probe runs, then each target gets the variant whose table it answers. Ticket 12 holds the
      pinned variant for these targets, as it does for the variants of ticket 26.
- [ ] Given the profile `generic`, when this ticket is done, then it selects the same nine
      scenarios as before, and the golden tests of the PHP node's nine pass unchanged.
- [ ] Given a record or measurement of a new scenario, when the PHP-hub adapter translates it,
      then it writes no row and says why, as it does for `processor`.
- [ ] Given `crates/imedge-domain/tests/profiles/datadog/NOTICE.md`, when the new excerpts land,
      then it names each file, the object identifiers kept, and that nothing else was changed;
      `LICENSE` stays verbatim.
- [ ] Given each new scenario, when it is read, then its comment names the MIB and the source of
      its object identifiers, and every profile that selects it without a walk of its family names
      a device check.

## Read first

- Touches: `scenarios/`, `profiles/`, `crates/imedge-domain/tests/profiles/`,
  `crates/imedge-domain/tests/profiles/datadog/`, `crates/imedge-domain/tests/profiles.rs`,
  `crates/imedge-adapter-php-hub/tests/`, `docs/ARCHITECTURE.md`
- `docs/CONVENTIONS.md`: third-party data keeps its licence beside it.
- `docs/GLOSSARY.md`: Device profile, Variant, Quirk.
- Golden path: `scenarios/cdp-neighbours.toml` for a neighbour table, `scenarios/cisco-cpu.toml`
  and `scenarios/cisco-process-cpu.toml` for a probe-chosen variant, `scenarios/hpe-thermal.toml`
  for a comment naming its source.
- The hand-off of ticket 26 (`.scratch/rust-migration-26-device-profiles.md`) for the Datadog
  excerpts and the device checks, and the licence table of `.scratch/device-research.md` for the
  walk sets.
- The seam: the walk replay of `crates/imedge-domain/tests/profiles.rs`.

## Blocked by

- docs/plan/rust-migration/28-php-catalogue-scenarios-parity.md

## Mode

unattended. The MIB texts are public and the walks are in hand, so no human input is needed for
the criteria. Stop and hand back if a MIB text cannot be read from a public source, if a table
needs a measured instance of several index parts that the node does not have yet (as Eaton's
power did in ticket 26), or after two review rounds that still block.

On 2026-11-24 the maintainer moved this ticket ahead of ticket 21, right after ticket 28. It leaves
`generic` unchanged, so the shadow comparison of ticket 21 does not wait for it.
