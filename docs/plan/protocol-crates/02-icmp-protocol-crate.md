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

## State (stopped 2026-12-22)

The session stopped on the first stop of the *Mode*: an old test that cannot stay unchanged.

- Built: `proto-icmp` (`Pinger::open`, `Pinger::kind`, `Pinger::echo(&[Ipv4Addr], &Echo)` answering
  `Vec<Option<Duration>>`, `SocketKind`; sockets, receiver thread, rounds, nonce, payload, pace,
  and the open error moved unchanged), with `LICENSE`, `README.md`, `NOTICE.md`, `publish = false`,
  a feature `testing` that opens the packets and the queue of a round to the unchanged unit tests
  of the ICMP adapter, and a test of an echo to 127.0.0.1 and to 192.0.2.1 through the public
  interface (seen to fail with the reply taken out). The ICMP adapter keeps `IcmpCollector::open`
  and `kind`, re-exports `SocketKind`, and translates `IcmpEcho`, the targets, and the answers.
- Green: the unit tests and `tests/icmp.rs` of the ICMP adapter, unchanged; clippy with and
  without `testing`; fmt.
- Red: `a_protocol_crate_on_the_core_or_icinga_or_outside_the_workspace_is_found` of
  `crates/imedge-node/tests/architecture.rs`. Its negative case hangs `icinga-api` below
  `socket2` and expects only `proto-tcp` to reach it. `proto-icmp` depends on `socket2` too, as
  the ICMP adapter did, so the check rightly names both crates. The fixture, not the check, assumes
  that `socket2` serves one protocol crate.
- The fix it needs: hang `icinga-api` below a dependency of `proto-tcp` alone, such as a made-up
  `helper`, instead of `socket2` (three lines). With it, all 34 structural tests passed. A
  protocol crate without `socket2` would need another socket library for a test's sake, against
  OPS-crates-chosen-per-port.
- Where it stands: the implementation is not committed. The patch lies in the worker's
  `.scratch/protocol-crates/02-icmp-wip.patch`, the test fix in
  `.scratch/protocol-crates/02-architecture-test-fix.patch`; both apply to the commit that adds
  this section's parent. The maintainer decides whether the fixture may change; then the patch
  lands with it and `scripts/check-all.sh` runs.
