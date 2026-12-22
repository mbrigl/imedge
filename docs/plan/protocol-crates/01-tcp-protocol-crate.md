# Ticket: The TCP protocol crate and the structural checks of protocol crates

## What to build

The tracer bullet. A protocol crate `proto-tcp` checks whether each of many addresses accepts a TCP
connection, with the attempts, the timeout, and the limit of parallel work its caller gives, and
answers per address. It depends on no crate of this workspace. The TCP adapter keeps its collector
and builds it on `proto-tcp`: it turns the scenario's request and the targets into the crate's
input, and the crate's answers into raw values and the answer of the poll. The structural test of
the workspace learns what a protocol crate is and holds the checks of the proposed ADRs that apply
to it. `docs/ARCHITECTURE.md` shows the new kind of crate.

## Acceptance criteria

- [ ] Given the tests of the TCP adapter before this ticket, when they run after it, then they pass
  unchanged, the test of parity with the PHP `tcp.check` included.
- [ ] Given `proto-tcp`, when `cargo metadata` is read, then it depends on no crate of this
  workspace and on no crate whose name starts with `icinga`, and the structural test says so.
- [ ] Given a protocol crate that depends on `imedge-domain`, when the structural test runs on such
  a graph, then it fails and names the crate.
- [ ] Given `proto-tcp`, when the structural test reads it, then it finds `LICENSE`, `README.md`,
  `NOTICE.md`, `license = "MIT"`, and `publish = false`, and its `NOTICE.md` names
  `im-edge/tcp-feature` for the moved `Mirrors` marker.
- [ ] Given the sources of the protocol crates and of the domain, when the structural test reads
  them, then it finds no word `icinga`.
- [ ] Given the sources of the protocol crates, when the structural test reads them, then it finds
  no identifier of an SNMP set request.
- [ ] Given the workspace, when the structural test reads `cargo metadata`, then no crate other
  than an adapter or a composition crate depends on `imedge-adapter-icinga`,
  `imedge-adapter-compat`, or a crate whose name starts with `icinga`.
- [ ] Given the new tests, when the traceability check reads them, then each cites the proposed
  ADR it verifies; the markers that cite ARC-composition-roots-only-wire stay as they are.
- [ ] Given the workspace, when the structural test reads `cargo metadata`, then no crate depends on
  `hivevm-pki` or `hivevm-tls`, and no protocol crate holds a scenario, a profile, a recorded walk
  reader, or a `.snmprec` file.
- [ ] Given `proto-tcp`, when its own tests run, then they show a reachable, a refused, and an
  unanswered address through its public interface.
- [ ] Given the branch, when `scripts/check-all.sh` runs, then it is green.

## Read first

- Touches: `crates/proto-tcp/`, `crates/imedge-adapter-tcp/`,
  `crates/imedge-node/tests/architecture.rs`, `Cargo.toml`, `THIRD-PARTY-NOTICES.md`,
  `docs/ARCHITECTURE.md`
- The proposed ADRs ARC-protocol-crates-beside-the-core, ARC-icinga-stays-at-the-edge,
  OPS-protocol-crates-start-here, OPS-protocol-crates-carry-their-notices,
  ARC-scenarios-stay-in-domain, OPS-pki-stays-until-mesh-ends: *Decision* and *Enforcement*.
- Glossary: Protocol crate, Adapter, Target, Scenario.
- Golden path: the existing checks of `architecture.rs` that read `cargo metadata` and sources.
- Seam: the port `PollCollector` of the TCP adapter, as its tests use it.

## Blocked by

- None (can start immediately)

## Mode

unattended; Review: own, as the tracer bullet.

- A test decides each criterion: the unchanged suite, the structural test, and the crate's tests.
- Scope: one new crate, one adapter, the structural test, two documents; a wrong result costs one
  revert of the ticket's commits.
- It touches nothing clause 8 of OPS-claude-code-human-merges keeps with the human, and it is the
  one open ticket.
- A wrong result shows as a failing test of the old suite or a red `scripts/check-all.sh`; the
  revert undoes it; the green old suite proves it right.
- Stop: an old test that cannot stay unchanged, a check of the proposed ADRs that the existing
  crates `imedge-wire` or `imedge-link` would fail in a way the ADR does not settle, or a third
  failed attempt at a red `scripts/check-all.sh`. Then the session leaves its state here and hands
  off.
