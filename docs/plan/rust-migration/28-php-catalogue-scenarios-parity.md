# Ticket: Hold the scenarios of the PHP catalogue that the PHP node does not run to the PHP node

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

Ticket 10 wrote 25 of the PHP node's SNMP scenarios as data. Nine of them are the ones the PHP
node runs, and golden files of the PHP node hold them. The other 16 rest on their public MIB
alone, because the PHP node runs none of them on its schedule:

`bgp-peers`, `cdp-config`, `cdp-neighbours`, `cisco-cpu`, `cisco-entity-sensors`, `filesystems`,
`installed-software`, `interface-stack`, `ip-addresses`, `ipv4-addresses`, `lm-fans`,
`lm-temperatures`, `lm-voltages`, `logical-entities`, `processes`, `storage`.

Since ticket 26, vendor profiles run several of them. The PHP-hub adapter writes their records into
the PHP hub's tables, so they must match what the PHP scenarios would write. The maintainer asked
on 2026-11-24 that they be held to the PHP node in two ways:

- **Behaviour:** the running PHP node runs each scenario on request (`snmp.scenario`) against
  walks that hold its tables. Its answers become golden files, as for the nine.
  - Walks come from the existing test walks, the BSD-licensed Datadog walks with their licence, and
    synthetic walks built from the MIB where neither holds a table.
- **Definition:** the session reads the PHP scenario classes of `snmp-feature` at the analysed
  commit of `docs/reference/README.md`. It compares them with each Rust scenario field by field:
  - objects read;
  - names, instances, and types of metrics and record fields;
  - intervals;
  - conversions and labels.

  Nothing is copied. Rust stays in its own words, and the scenarios carry the marker
  `LICENSE-PENDING(im-edge/snmp-feature@e264775)` of `docs/CONVENTIONS.md`.

For each of the 16, the hand-off states one of three verdicts:
- equal to PHP;
- changed to match PHP;
- deliberately different, with the reason.

A difference that changes what the PHP hub stores is changed to match PHP, unless the PHP node is
demonstrably wrong; then the maintainer decides.

## Acceptance criteria

- [ ] Given each of the 16 scenarios and a walk that holds its tables, when the PHP node runs it
      by `snmp.scenario` and the Rust node replays the same walk, then both yield the same
      records and measurements, or the hand-off names the difference and its verdict.
- [ ] Given a scenario whose tables no available walk holds, when no synthetic walk can stand in,
      then the hand-off says so and the comparison of definitions alone decides it.
- [ ] Given the PHP scenario classes at the analysed commit, when each is compared with its Rust
      scenario, then every difference in objects, names, instances, types, intervals, or
      conversions is listed with its verdict.
- [ ] Given the golden files this ticket records, when the PHP-hub adapter translates the Rust
      records, then the rows match the PHP node's stream entries, as the golden test of the
      adapter does for the nine.
- [ ] Given `scenarios/LICENSE-PENDING.md`, when this ticket is done, then it names every
      scenario that now rests on reading or running the PHP node.

## Read first

- Touches: `scenarios/`, `crates/imedge-domain/tests/`, `crates/imedge-adapter-php-hub/tests/`,
  `crates/imedge-contract-tests/`, `docs/backlog/`
- `scenarios/LICENSE-PENDING.md`, `docs/CONVENTIONS.md` (the marker), and
  `docs/reference/README.md` (the analysed commit of `snmp-feature`).
- The hand-off of ticket 25, for how the PHP node was run with `snmp.scenario`.

## Blocked by

- docs/plan/rust-migration/26-device-profiles.md

## Mode

unattended. Stop and hand back if the PHP node cannot run a scenario on request, or if a
difference would change what the PHP hub stores and the PHP node looks wrong.
