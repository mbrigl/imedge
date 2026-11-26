# Ticket: Make the device profiles hold where the provisional answers contradict them

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

Ticket 33 answered every `device_check` of the profiles provisionally from public sources, as
`[[provisional_answer]]` entries in `profiles/*.toml`. Several answers contradict what a profile
assumes. The maintainer will not get captures of real devices soon (2026-11-26), so the profiles
are to hold now under both readings: what the profile assumed, and what the public sources say.
Ticket 27 confirms later.

The contradictions ticket 33 reported, each to be checked against its answer and source:

- **Cisco IOS-XE:** routers on 17.x do not name IOS-XE in sysDescr, so `cisco-ios-xe` may not
  match them. Cisco serves CISCO-IETF-BFD-MIB, not BFD-STD-MIB.
- **Juniper Junos:** BFD lies under Juniper's own branch (1.3.6.1.4.1.2636.5.3.1), and ENTITY-MIB
  is largely missing.
- **Fortinet FortiOS:** over SNMPv3 a VDOM is chosen by a suffix on the user name, not by the
  context name; over v2c by the `community-vdom` form.
- **MikroTik RouterOS:** OSPF-MIB only from 7.25.
- **HPE iLO 5:** getBulk of at most 5 rows.
- **Eaton:** the check names Network-M2, a UPS card, not an ePDU module.
- **LANCOM:** the prefix 2356 also matches LCOS SX switches.

For each, the session changes the profile as data so that it holds under both readings, where
that is possible without guessing a third time: wider match rules, a variant probed at run time,
a quirk, a lower bulk limit, or an alternative scenario. Where a vendor MIB is public and its
licence allows it (CISCO-IETF-BFD-MIB, Juniper's BFD MIB), a scenario for it may be added, with
golden files from synthetic walks built from the MIB. Where the fix needs code, such as choosing a
FortiGate VDOM by an SNMPv3 user-name suffix, it is built generically in the SNMP adapter and the
profile carries the vendor rule as data. Nothing that only the PHP hub needs changes.

Each changed profile keeps its `device_checks` and provisional answers, and says in its comment
which change rests on a public source only, for ticket 27.

## Acceptance criteria

- [ ] Given each contradiction above, when the hand-off is read, then it says what changed in the
      profile, or why nothing changed.
- [ ] Given a Cisco IOS-XE 17 router whose sysDescr does not name IOS-XE, when the node selects a
      profile, then it selects one that runs the IOS-XE scenarios, and an IOS router still
      selects `cisco-ios`.
- [ ] Given a FortiGate with two VDOMs polled over SNMPv3, when the node walks the VDOM contexts,
      then it reaches each VDOM by the user-name rule, and over v2c by the community rule.
- [ ] Given an iLO 5, when the node polls it, then no request asks for more than 5 rows at once.
- [ ] Given a Junos or Cisco device that serves only its vendor BFD MIB, when the node polls it,
      then it reports the BFD sessions, or the hand-off says why this waits for ticket 27.
- [ ] Given the profiles' tests and golden files, when they run, then each change is covered by a
      synthetic walk.
- [ ] Given the PHP-scope switch `[snmp] php-scenarios = true`, when the node polls any of these
      devices, then it runs exactly the PHP node's scenarios as before.

## Read first

- Touches: `profiles/`, `scenarios/`, `crates/imedge-domain/`, `crates/imedge-adapter-snmp/`,
  `crates/imedge-domain/tests/`
- The `[[provisional_answer]]` entries of each profile, the hand-off of ticket 33
  (`.scratch/rust-migration-33-walk-capture-and-anonymisation.md`), and ticket 27.

## Blocked by

- docs/plan/rust-migration/33-walk-capture-and-anonymisation.md

## Mode

unattended; the maintainer asked for it on 2026-11-26 since captures will not come soon. Stop
where a change would rest on a guess no public source backs, and leave it to ticket 27.
