# Ticket: Translate all SNMP scenarios into data with golden files

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

A developer adds or fixes an SNMP scenario without reading PHP. The 25 scenarios of `scenarios.json`
and the five that exist only as PHP classes (BGP4v2, Cisco VRF, Cisco sensors, CPU of older Cisco
devices, ipAddrTable) become scenario data. The conversions and lookup maps the scenarios need
belong to the mapping of the domain. Destinations keep the tables, columns, and metrics of today,
as the schema description of the protocol and schema ticket names them.

The TCP and ICMP scenarios of the TCP and ICMP ticket are Rust constructors today
(`Scenario::tcp` and `Scenario::icmp` in `crates/imedge-domain/src/scenario.rs`). They become
scenario data in the same form, as ARC-protocol-neutral-scenarios §5 requires, and the
constructors go.

While the upstream licence is unsettled, the session writes each scenario from the public MIB it
reads, not from `scenarios.json` or the PHP classes. Equality with the PHP node is proven by
running the PHP node on the same recorded walks and comparing the results, never by reading its
scenario files. Each scenario carries the marker of `docs/CONVENTIONS.md` with the kind `interface`
for its destination tables, columns, and metrics. A scenario whose output neither its MIB nor
the PHP node's results settle, such as a vendor quirk, is left out, named in the doubts, and
recorded in the backlog. Once `docs/reference/README.md` records a licence of `snmp-feature`, the
session may translate `scenarios.json` and the PHP classes directly, and the markers go as
`docs/CONVENTIONS.md` says.

## Acceptance criteria

- [ ] Given each recorded walk, when it is replayed through the mapping, then the inventory rows and
      measurements equal the golden file taken from the PHP node.
- [ ] Given a scenario definition with an error, when the workspace builds, then the build fails
      naming the scenario.
- [ ] Given the TCP and the ICMP scenario, when the workspace builds, then both are read from
      scenario data and their tests pass unchanged.
- [ ] Given the SNMP collector crate, when its code is searched, then it holds no mapping logic.

## Read first

- Touches: `crates/imedge-domain/`, `scenarios/`, `crates/imedge-domain/tests/golden/`,
  `crates/imedge-node/` (the scenarios the composition root builds)
- [ARC-protocol-neutral-scenarios](../../adr/ARC-protocol-neutral-scenarios.md).
- Glossary: **Scenario**, **Mapping**, **Recorded walk**, **Inventory record**.

## Blocked by

- docs/plan/rust-migration/02-baseline.md
- docs/plan/rust-migration/09-snmp-collector.md
- docs/plan/rust-migration/04-protocol-and-schema.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md). The
session decides behaviour the MIB leaves open and names each such decision in the doubts of its
hand-off. Before it starts, it checks whether `docs/reference/README.md` records a licence of
`snmp-feature`; without one it works from the MIBs as above and does not stop.
