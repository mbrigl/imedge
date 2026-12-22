# Ticket: The SNMP protocol crate with get, getNext, getBulk, and walk

## What to build

A protocol crate `proto-snmp` queries many SNMP targets at once with get, getNext, getBulk, and
walk, for SNMP v1, v2c, and v3 with every authentication and privacy protocol of G-2, over a few
shared UDP sockets, with the caches of engines, master keys, and clients the SNMP adapter keeps
today. It has types of its own for object identifiers, values, variable bindings, credentials,
security, operations, targets, and errors, and no set request. The SNMP adapter keeps its port
`SnmpPort` and builds it on `proto-snmp`: it applies the context rules of the device profile,
translates the application crate's SNMP words into the crate's and back, and forwards its hooks
for tests to the crate's. The crate's README states the patch entry of async-snmp a consumer adds,
and the crate carries a test of the DES padding of a whole block.

## Acceptance criteria

- [ ] Given the tests of the SNMP adapter that touch queries, credentials, limits, routing,
  sockets, DES padding, the read only rule, the simulator, throughput, and the agent, when they
  run after this ticket, then they pass unchanged.
- [ ] Given `proto-snmp`, when the structural test runs, then it holds for it, and it finds no
  identifier of a set request in its sources.
- [ ] Given `proto-snmp` built against the patched async-snmp, when its padding test decodes an
  answer whose DES padding is a whole block, then the answer is read; built against the release
  0.18.1 unpatched, the same test fails.
- [ ] Given the padding test, when its manifest entries are read, then it needs no
  dev-dependency, so that a workspace that does not hold `proto-snmp` as a member runs it.
- [ ] Given a credential of any kind, when `proto-snmp` formats it for a log or a debug output, then
  no community, password, or key appears (Q-4).
- [ ] Given the README of `proto-snmp`, when a reader follows it, then it names the
  `[patch.crates-io]` entry with the git URL of this repository and a pinned revision.
- [ ] Given the branch, when `scripts/check-all.sh` runs, then it is green.

## Read first

- Touches: `crates/proto-snmp/`, `crates/imedge-adapter-snmp/src/lib.rs`, `clients.rs`,
  `convert.rs`, `des.rs`, `keys.rs`, `Cargo.toml`, `docs/ARCHITECTURE.md`
- The proposed ADRs of ticket 01 and OPS-consumers-name-async-snmp-patch; the accepted
  OPS-async-snmp-patched-locally, OPS-snmp-client-sockets-without-reuseaddr,
  OPS-crates-chosen-per-port, SEC-collectors-only-read.
- Glossary: Credential, Target, Protocol crate.
- Golden path: tickets 01 and 02.
- Seam: the port `SnmpPort` as the adapter's tests use it; the hooks `cached_clients` and
  `built_clients`.

## Blocked by

- docs/plan/protocol-crates/02-icmp-protocol-crate.md

## Mode

unattended; Review: own, since it touches credentials. The review checks it against the threats
of the specification: no credential logged, no write to a device.

- A test decides each criterion; the scope is one crate and the SNMP adapter's client; a revert
  undoes it.
- It is the one open ticket.
- A wrong result shows as a failing old test, the padding test, or the test of formatted
  credentials; the green old suite proves it right.
- Stop: an old test that cannot stay unchanged, a translation that would change what a target
  receives on the wire, or a third failed attempt at a red `scripts/check-all.sh`.
