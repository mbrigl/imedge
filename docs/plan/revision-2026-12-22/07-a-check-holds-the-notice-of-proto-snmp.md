# Ticket: A check fails where proto-snmp does not name a local change of async-snmp

## What to build

`proto-snmp` builds on the copy of async-snmp under `vendor/async-snmp`, which differs from the
release in local changes. `vendor/NOTICE.md` lists them, and each is marked in the copy by a
comment that begins `Local patch of imedge-rs`. The crate's `NOTICE.md` and `README.md` must name
each change the crate depends on, since a consumer patches its own workspace
([OPS-consumers-name-async-snmp-patch](../../adr/OPS-consumers-name-async-snmp-patch.md),
[OPS-protocol-crates-carry-their-notices](../../adr/OPS-protocol-crates-carry-their-notices.md)).
Ticket 03 of the spec `protocol-crates` named only the padding change in both files, and the
first review sent it back as a must-fix: the client sockets without `SO_REUSEADDR` were missing.
Ticket 05 added the third change by hand. No check holds the count.

This ticket adds a check, in the structural test `crates/imedge-node/tests/architecture.rs` beside
`each_protocol_crate_carries_its_licence_and_notices`, or in a script, as the session judges. It
fails:

- where a change that `vendor/NOTICE.md` lists is not named, by the function `vendor/NOTICE.md`
  names for it, in `NOTICE.md` and in `README.md` of `proto-snmp`;
- where a file of the copy holds a comment `Local patch of imedge-rs` and no listed change names
  that file.

Today the copy holds seven such comments in four files (`src/util.rs`, `src/message/v3.rs`,
`src/transport/udp.rs`, `src/notification/mod.rs`). The crate's files name the changes by what
they do, not by `decode_scoped_pdu` or `UdpTransportBuilder::build`. So the same change rewords
the two notices of the crate to name each change by its function.

## Acceptance criteria

- [ ] Given the tree after the change, with the notices of `proto-snmp` reworded to name each
      change by its function, when the check runs, then it passes.
- [ ] Given a copy of the files in which `proto-snmp/NOTICE.md` names two of the three changes,
      when the check runs on it, then it fails naming the missing change; the case is a fixture of
      the test, and the test is seen to fail on it.
- [ ] Given a fourth change listed in `vendor/NOTICE.md` and named in neither file of the crate,
      when the check runs, then it fails.
- [ ] Given a comment `Local patch of imedge-rs` in a file of the copy that no listed change names,
      when the check runs, then it fails naming the file.

## Read first

- Touches: `crates/imedge-node/tests/architecture.rs`, `crates/proto-snmp/NOTICE.md`,
  `crates/proto-snmp/README.md`, `vendor/NOTICE.md`.
- `docs/CONVENTIONS.md`: *A check's cases are a table*, *A self-test asserts what it builds*.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Its cases decide its criteria.
- Its scope is one structural test and the wording of two notices, and a wrong result costs one
  revert.
- It touches nothing OPS-claude-code-human-merges keeps with the human.
- A wrong check shows in its fixtures, each seen to fail.
- The stop: where the names of the changes cannot be read without a parser of Markdown beyond
  matching lines, the session hands off with a proposed form of the list.
