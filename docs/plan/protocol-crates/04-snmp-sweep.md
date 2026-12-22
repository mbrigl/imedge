# Ticket: The sweep of discovery in the SNMP protocol crate

## What to build

`proto-snmp` sweeps addresses with one SNMP get of the objects its caller names, sent at the
caller's pacing from one UDP socket that hears every answer, and hands each answer to the caller.
The caller can read the sweep's progress and stop it. The SNMP adapter's `SnmpDiscovery` keeps its
port `DiscoveryPort` and builds on the crate's sweep, passing the objects of discovery of the
domain, the community, and the pacing.

## Acceptance criteria

- [ ] Given the discovery tests of the SNMP adapter and of the application crate, when they run
  after this ticket, then they pass unchanged.
- [ ] Given a sweep of `proto-snmp` over a range with one answering simulator, when it finishes,
  then the caller received that answer, and the progress reports the requests and bytes sent.
- [ ] Given `proto-snmp`, when the structural test runs, then it still holds.
- [ ] Given the branch, when `scripts/check-all.sh` runs, then it is green.

## Read first

- Touches: `crates/proto-snmp/`, `crates/imedge-adapter-snmp/src/discovery.rs`,
  `docs/ARCHITECTURE.md`
- The ADRs of ticket 03; Q-4 and the allowed networks in the specification.
- Glossary: Allowed networks, Credential.
- Seam: the port `DiscoveryPort` as the adapter's tests use it.

## Blocked by

- docs/plan/protocol-crates/03-snmp-client-crate.md

## Mode

unattended; Review: own, since the sweep sends a community. The review checks that no address
outside the allowed networks receives it.

- A test decides each criterion; the scope is the sweep; a revert undoes it.
- It is the one open ticket.
- A wrong result shows as a failing old test; the green old suite proves it right.
- Stop: an old test that cannot stay unchanged, or a third failed attempt at a red
  `scripts/check-all.sh`.
