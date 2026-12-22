# Ticket: The trap receiver in the SNMP protocol crate

## What to build

`proto-snmp` receives SNMP v1, v2c, and v3 traps and informs on one UDP socket its caller binds or
passes, asks the caller's judgement for each through a trait of its own, acknowledges each inform
it accepted, and hands each accepted trap to the caller in its own type. The caller names the file
of the engine's identity and boots. The SNMP adapter's `TrapReceiver` keeps its settings and builds
on the crate's receiver: it implements the judgement with the application crate's intake and builds
the domain's trap.

## Acceptance criteria

- [ ] Given the trap tests of the SNMP adapter, the socket passed by systemd among them, when they
  run after this ticket, then they pass unchanged.
- [ ] Given a receiver of `proto-snmp` whose judgement refuses a source, when an inform arrives
  from it, then the inform stays unacknowledged and the caller receives no trap.
- [ ] Given `proto-snmp`, when the structural test runs, then it still holds, and no log line of
  the receiver names a community, a user, or a key.
- [ ] Given the branch, when `scripts/check-all.sh` runs, then it is green.

## Read first

- Touches: `crates/proto-snmp/`, `crates/imedge-adapter-snmp/src/traps.rs`, `docs/ARCHITECTURE.md`
- The ADRs of ticket 03 and the accepted OPS-trap-socket-passed-by-systemd; G-10.
- Seam: `TrapReceiver` and the intake, as the adapter's trap tests use them.

## Blocked by

- docs/plan/protocol-crates/04-snmp-sweep.md

## Mode

unattended; Review: own, since it touches credentials of SNMPv3 users. The review checks it
against the threats of the specification.

- A test decides each criterion; the scope is the receiver; a revert undoes it.
- It is the one open ticket.
- A wrong result shows as a failing old trap test; the green old suite proves it right.
- Stop: an old test that cannot stay unchanged, a change of the engine file's format or path, or
  a third failed attempt at a red `scripts/check-all.sh`.
