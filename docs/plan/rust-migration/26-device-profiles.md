# Ticket: Choose scenarios per device by profiles kept as data

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

An operator adds support for a new device family by adding data, not code. A device profile
matches a target by the longest prefix of its sysObjectID, then by a pattern on sysDescr, then by
priority. It selects the scenarios that run on the target and carries the target's quirks: limits
for bulk requests, 32-bit counters where 64-bit ones are missing or broken, timeouts, and the rules
for SNMP contexts such as `community@context` or an SNMPv3 context name. A scenario that has
several vendor variants declares a probe, so that the profile or the probe picks the variant whose
table the device answers.

The session writes a first catalogue of device families common in German-speaking enterprise and
provider networks:

- Cisco IOS-XE and NX-OS;
- Juniper Junos;
- Arista EOS;
- HPE Aruba;
- Fortinet FortiOS;
- LANCOM;
- MikroTik;
- UPS and PDU devices;
- server management controllers (iDRAC, iLO);
- Linux hosts with net-snmp.

Each family gets a profile with the scenarios its public MIBs support. Where only a guess is
possible, the profile says so and names what a real device has to confirm.

The maintainer has no test devices yet (2026-11-22). The session tests with:

- synthetic walks built from the public MIBs;
- walks of the BSD-licensed DataDog integrations-core data set, whose licence permits copying with
  attribution;
- walks the session records itself from containers such as net-snmp or FRR in the Dev Container.

LibreNMS walks are GPL-licensed and serve only as local reference; nothing of them enters the
repository. A profile confirmed on a real device later changes as data, through the ticket for
real device walks.

The research of 2026-11-22 compared how LibreNMS, Datadog, snmp_exporter, Zabbix, and Observium
organise profiles. It recommends the structure above.

## Acceptance criteria

- [ ] Given two targets whose sysObjectIDs match profiles of different specificity, when the node
      classifies them, then each gets the most specific profile, and a target without a match gets
      the generic profile.
- [ ] Given a profile with a quirk such as a bulk limit or 32-bit counters, when its target is
      polled, then the quirk applies to that target only.
- [ ] Given a scenario with two vendor variants, when a target answers only the table of one, then
      the probe selects that variant.
- [ ] Given a new device family added as a profile file only, when the workspace builds and the
      tests run, then the family is recognised without a code change.
- [ ] Given each profile of the catalogue, when its test walk is replayed, then its scenarios
      produce records. A profile that rests on a guess names the device check it still needs.

## Read first

- Touches: `profiles/`, `crates/imedge-domain/`, `crates/imedge-app/`, `crates/imedge-node/`,
  `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- [ARC-protocol-neutral-scenarios](../../adr/ARC-protocol-neutral-scenarios.md),
  [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md).
- Glossary: **Scenario**, **Scenario definition**, **Target**.
- The scenario definitions under `scenarios/` and their build-time check.

## Blocked by

- docs/plan/rust-migration/13-metric-store.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md). Stop
before copying a GPL-licensed walk or an upstream PHP file into the repository.
