# Ticket: The ICMP protocol crate

## What to build

A protocol crate `proto-icmp` sends ICMP echo requests to many addresses through one socket, an
unprivileged ICMP socket or a raw one as the host allows, and answers per address with what came
back and when. It sends nothing but echo requests. The ICMP adapter keeps its collector and builds
it on `proto-icmp`, turning the scenario's request and targets into the crate's input and the
crate's answers into raw values and the answer of the poll.

## Acceptance criteria

- [ ] Given the tests of the ICMP adapter before this ticket, when they run after it, then they
  pass unchanged.
- [ ] Given `proto-icmp`, when the structural test of ticket 01 runs, then it holds for it: no
  dependency on the workspace's core or on Icinga, the licence files, and `publish = false`.
- [ ] Given `proto-icmp`, when its own tests run, then an echo to the loopback address is answered
  through its public interface, or the test says why the host refuses both kinds of socket.
- [ ] Given the branch, when `scripts/check-all.sh` runs, then it is green.

## Read first

- Touches: `crates/proto-icmp/`, `crates/imedge-adapter-icmp/`, `Cargo.toml`, `docs/ARCHITECTURE.md`
- Ticket 01's crate `proto-tcp` as the golden path, and the proposed ADRs it names.
- Glossary: Protocol crate, Target.
- Seam: the port `PollCollector` of the ICMP adapter, as its tests use it.

## Blocked by

- docs/plan/protocol-crates/01-tcp-protocol-crate.md

## Mode

unattended; Review: own.

- A test decides each criterion; the scope is one crate and one adapter; a revert undoes it.
- It touches nothing the harness ADR keeps with the human and is the one open ticket.
- A wrong result shows as a failing old test; the green old suite proves it right.
- Stop: an old test that cannot stay unchanged, or a third failed attempt at a red
  `scripts/check-all.sh`.
