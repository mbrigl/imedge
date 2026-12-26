# The profiles and scenarios were never held to a walk of a real device

**Observed.** Every walk the tests replay is synthetic or public, or comes from the Dev
Container's own `snmpd` and FRR. Ticket 27 of the rust-migration plan, "take real device walks
into the tests, anonymised", was to hold the scenarios and profiles to real devices. It waited
for captures, which the maintainer had not taken (2026-11-22). The maintainer decided on
2026-12-23 that it leaves the plan and waits here; the ticket file stands in the history
(`docs/plan/rust-migration/27-real-device-walks.md`).

Ticket 33 built what the capture needs: the capture and anonymisation tool, its checklist, one
real capture of the Dev Container's `snmpd` with FRR in the default VRF, and provisional answers
to every profile's device checks from public sources. Ticket 34 made the profiles follow those
answers. What is left needs real devices:

- the maintainer's captures, taken with `tools/walks/walks.py`, and the maintainer's review of
  each report before a walk enters the repository;
- the device checks that ticket 25 (BGP4v2 and VRF), ticket 26 (device profiles), and ticket 29
  (standard MIB scenarios: LLDP, OSPF, BFD, UCD-SNMP, Cisco's memory pools) left for a real
  device; the `device_checks` of each profile under `profiles/` hold them all;
- two FRR instances in the Dev Container, one with a BGP session in the default VRF and one in
  another VRF. Ticket 25 stood in for them with agents of async-snmp in process, which the
  maintainer accepted on 2026-11-22. `tools/walks/lab.sh` runs two bgpd with a session between them
  in the default VRF. Another VRF needs `NET_ADMIN` in the Dev Container, or podman or docker inside
  it. On 2026-12-26 the container had neither: its effective capabilities were empty, `ip link add`
  of a VRF was refused under sudo too, and no podman or docker was installed.

**Where.** `tools/walks/` (`walks.py`, `checklist.toml`, `lab.sh`), README.md *Capturing the
walk of a device*, `crates/imedge-domain/tests/captured.rs` and `captured/`, `profiles/` (their
`device_checks`, and the comments that name this entry), and `scenarios/`. A test of this work
cites the successors of the ADRs the hub plan superseded:
[ARC-php-schema-in-shared-crate](../adr/ARC-php-schema-in-shared-crate.md) and
[DAT-metrics-local-sensor-value-travels](../adr/DAT-metrics-local-sensor-value-travels.md).

**Next.** It waits for the maintainer's captures of real devices. Once captures exist, a ticket
with the human takes them in, with these criteria of ticket 27:

- Given each anonymised walk, when it is replayed, then its profile and scenarios produce the
  records the golden file holds. The golden files come from the Rust node and, where the PHP node
  runs the scenario, from the PHP node.
- Given the device checks that tickets 25, 26, and 29 listed, when a walk of such a device
  exists, then each check is answered in the hand-off, and ticket 33's provisional answer is
  confirmed or corrected. A profile changes as data where the device differs.
- Given two FRR instances, once the Dev Container has `NET_ADMIN` or runs podman or docker, with
  a BGP session in the default VRF and one in another VRF, when the node polls them over SNMP,
  then it reports both peers with their VRF.
