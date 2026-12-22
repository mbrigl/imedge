# OPS-consumers-name-async-snmp-patch: Each workspace that builds the SNMP protocol crate names the patched async-snmp of this repository in its own patch section

- **Status:** 🟡 proposed
- **Date:** 2026-12-22
- **Deciders:** Project maintainer
- **Applies to:** the SNMP protocol crate, its README, its tests of the patched behaviour, and the `[patch.crates-io]` entry of every workspace that builds it

## Context

This workspace builds async-snmp 0.18.1 from a copy under `vendor/async-snmp/`
([OPS-async-snmp-patched-locally](OPS-async-snmp-patched-locally.md)). `vendor/NOTICE.md` names
three changes against the release:

1. `decode_scoped_pdu` accepts a whole block of DES and 3DES padding (8 octets instead of 7);
2. `NotificationReceiverBuilder::socket` takes a UDP socket the caller bound
   ([OPS-trap-socket-passed-by-systemd](OPS-trap-socket-passed-by-systemd.md));
3. the client sockets bind without `SO_REUSEADDR`
   ([OPS-snmp-client-sockets-without-reuseaddr](OPS-snmp-client-sockets-without-reuseaddr.md)).

The SNMP protocol crate of
[ARC-protocol-crates-beside-the-core](ARC-protocol-crates-beside-the-core.md) takes these three
behaviours with it. Cargo honours a `[patch]` section only in the root manifest of the workspace
that builds. So the discovery solution, built in its own workspace, would get the unpatched
release, and with it a device that pads DES with a whole block would answer no request (G-2).
Until the crate takes change 2, nothing would fail at build time. Since the trap receiver moved
into the crate, the build fails without the patch.

The state upstream on 2026-12-22, read from the package async-snmp 0.19.1 of crates.io
(released 2026-12-01):

- change 1 is still missing: `src/message/v3.rs` limits the suffix of DES and 3DES to 7
  (line 414);
- change 2 is no longer needed: 0.19.0 lets a notification receiver take a supplied socket
  ("Agents and notification receivers support mixed UDP/TCP listener sets, supplied sockets",
  CHANGELOG);
- change 3 can be had without a patch: `UdpTransportBuilder::from_socket` (`src/transport/udp.rs`
  line 710) takes a socket the caller bound, which the crate can bind without `SO_REUSEADDR`;
- 0.19 breaks the interface of 0.18 and has a migration guide.

The draft of the upstream report of change 1 stands in `vendor/async-snmp-upstream-issue.md`.
It has not been sent; the maintainer decides whether and when.

## Decision

We will make each workspace that builds the SNMP protocol crate patch async-snmp with this
repository's copy.

1. The README of the SNMP protocol crate must state the patch entry a consumer adds. The entry
   names the git URL of this repository and a pinned revision.
2. The SNMP protocol crate must carry a test of the padding.
   - The test must fail when async-snmp drops an answer whose DES padding is a whole block.
   - The test must need no dev-dependency, so that a consumer runs it with `cargo test -p` of
     the crate in its own workspace.
3. A consumer must pin the patch entry and the SNMP protocol crate to one revision of this
   repository.
4. The maintainer must supersede this ADR once the SNMP protocol crate builds on a release of
   async-snmp that accepts a whole block of padding.

**Out of scope:**

- the move to async-snmp 0.19 and the end of changes 2 and 3, for a later ADR under
  [OPS-crates-chosen-per-port](OPS-crates-chosen-per-port.md);
- the sending of the upstream report.

## Latitude

None.

## Alternatives considered

- **A git dependency on a fork, named in the SNMP protocol crate itself.** A git dependency
  reaches every consumer, unlike a patch. The fork needs a repository of its own and its upkeep.
  A crate with a git dependency cannot be published on crates.io, and each consumer's
  `deny.toml` must allow the fork.
- **A fork published on crates.io under a name of its own.** It reaches every consumer by version
  and allows publishing the protocol crate. It is a second SNMP library to keep, released for
  three lines of change, and its name competes with the original on crates.io.
- **The fix upstream first, the extraction after.** No duty for any consumer. The extraction would
  wait on a maintainer outside this project, with no date.
- **A workaround inside the protocol crate.** Change 1 sits in the decoding of a decrypted PDU
  inside async-snmp. No caller can reach it, so the crate cannot work around it.
- **No measure; the consumer learns it.** The discovery solution would lose the answers of the
  devices that pad a whole block, silently.

## Sources / Prior art

- The Cargo Book, "Overriding Dependencies", the `[patch]` section and the workspace root,
  <https://doc.rust-lang.org/cargo/reference/overriding-dependencies.html>.
- The Cargo Book, "Specifying Dependencies": Cargo looks for the named package anywhere inside a
  git repository, <https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html>.
- async-snmp 0.19.1 as crates.io publishes it: `CHANGELOG.md`, `src/message/v3.rs`,
  `src/transport/udp.rs`.
- `vendor/NOTICE.md`, `vendor/async-snmp-upstream-issue.md`, and
  `vendor/async-snmp-upstream-issue-so-reuseaddr.md` at `ee33bbdd`.
- `crates/imedge-adapter-snmp/tests/des_padding.rs`, the test of change 1 at the adapter.

## Consequences

- Positive: a consumer that forgets the patch sees a failing test of the crate instead of silent
  timeouts.
- Positive: the patch stays one copy in one repository.
- Negative / trade-offs: every consumer carries one line it does not own, and moves it with each
  pin.
- Negative / trade-offs: the test of clause 2 runs only where the consumer runs the crate's
  tests. A consumer that runs only its own tests is not warned.
- Follow-ups: the move to async-snmp 0.19, which ends changes 2 and 3 and leaves change 1; the
  upstream report of change 1.

## Enforcement

The test of clause 2 in the SNMP protocol crate cites this ADR with `Verifies:`. It decodes an
answer whose DES padding is a whole block and fails when it is dropped.

**Not mechanically decidable:** clauses 1, 3, and 4. Clause 1 is held by the review of the crate's
README, and clauses 3 and 4 concern other repositories and releases upstream.
