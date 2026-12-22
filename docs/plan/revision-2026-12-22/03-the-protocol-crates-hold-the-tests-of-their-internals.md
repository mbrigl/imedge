# Ticket: The protocol crates hold the unit tests of their own internals

## What to build

The extraction kept every test of the adapters byte for byte. So the unit tests of what moved into
the protocol crates stayed in the adapters, and the crates open their internals to them through
their feature `testing`:

- `proto-snmp` opens `ClientCache`, `ClientKey`, `Entry`, `Staleness`, `privacy`,
  `salts_exhausted`, `staleness`, `value`, `DesEpoch`, `FILE`, `KeyCache`, `derive`, `Pace`,
  `SKIPPED_PER_LOOK`, `des_state`, and `open_engine`, some with types of async-snmp in their
  signatures. The modules `clients.rs`, `des.rs`, `keys.rs`, and `convert.rs` of
  `imedge-adapter-snmp` now hold only these tests and wrappers for them, and `ClientKey` and
  `ClientCache` are generic over the credential only so that the adapter's test of the cache
  compiles unchanged;
- `proto-icmp` opens the packets, `Reply`, `Requests`, `Arrival`, `ARRIVALS_PER_TARGET`, and
  `Shared` with public fields for the unit tests of `imedge-adapter-icmp`;
- `proto-tcp` opens `Checker::running` for the tests of `imedge-adapter-tcp`.

A consumer's workspace therefore runs no test of the client cache, the DES boots epoch, the key
cache, the reading of errors, or the pace of a sweep. The hand-offs of tickets 02 to 05 of the
spec `protocol-crates` named this as their price, and the hand-off of the branch left it to the
maintainer.

This ticket moves each such unit test into the protocol crate whose internals it tests, in the
crate's words, as a `#[cfg(test)]` test of the crate. It narrows each feature `testing` to what a
test of an adapter still needs through the adapter's interface. It makes `ClientKey` and
`ClientCache` concrete again where nothing else needs them generic, and deletes the modules of
the adapter that hold nothing else. The node behaves as before.

If the human keeps the second half of G-12 in ticket 01, this ticket is deleted unworked.

## Acceptance criteria

- [ ] Given the moved tests, when `cargo test -p proto-snmp`, `-p proto-icmp`, and `-p proto-tcp`
      run, then each moved test passes, and the hand-off names, for each, the change taken out
      with which it was seen to fail.
- [ ] Given `scripts/sensor-tests-kept.sh` over the change, when it lists a removed test, then the
      hand-off names the test of the crate it moved to.
- [ ] Given the change, when `scripts/check-outside-consumer.sh` runs on instruction, then the
      outside workspace runs the moved tests of `proto-icmp` and `proto-snmp`.
- [ ] Given the feature `testing` of each protocol crate after the change, when
      `scripts/sensor-test-hooks.sh` runs, then it lists no hook of a protocol crate that only a
      moved test used.
- [ ] Given the tests of the adapters' interfaces (`tests/*.rs` of the three adapters), when they
      run, then they pass unchanged.

## Read first

- Touches: `crates/proto-snmp/src/{lib,clients,convert,des,keys,sweep,traps}.rs`,
  `crates/proto-icmp/src/{lib,packet,receiver}.rs`, `crates/proto-tcp/src/lib.rs`, their
  `Cargo.toml`, `crates/imedge-adapter-snmp/src/{lib,clients,convert,des,keys,discovery,traps}.rs`,
  `crates/imedge-adapter-icmp/src/lib.rs`, `crates/imedge-adapter-tcp/src/lib.rs`, their
  `Cargo.toml`, `docs/ARCHITECTURE.md` (*Protocol crates*, the SNMP adapter).
- [OPS-consumers-name-async-snmp-patch §2](../../adr/OPS-consumers-name-async-snmp-patch.md): no
  dev-dependency of `proto-snmp`.
- `docs/CONVENTIONS.md`: *A hook for tests stays out of the public API*.
- [`AGENTS.md` §5](../../../AGENTS.md#5-quality-bar--definition-of-done): each existing test
  the diff changes or removes has a reason.

## Blocked by

- docs/plan/revision-2026-12-22/01-g-12-says-what-a-test-decides.md

## Mode

unattended:

- The suites of the crates and adapters decide its criteria.
- Its scope is the three protocol crates and their adapters, and a wrong result costs one revert.
- It touches nothing OPS-claude-code-human-merges keeps with the human. G-12 no longer freezes the
  old tests once ticket 01 lands.
- Its review checks it against the threats of the specification
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)), since it moves
  the tests of the key cache, the DES boots epoch, and the reading of privacy errors (Q-4).
- A test lost in the move shows in `scripts/sensor-tests-kept.sh`, which the review reads; each
  moved test is seen to fail with its change taken out.
- The stop: where a test cannot move without a dev-dependency of `proto-snmp`, or without
  changing what it asserts, the session leaves that test in the adapter and names it in the
  hand-off.
