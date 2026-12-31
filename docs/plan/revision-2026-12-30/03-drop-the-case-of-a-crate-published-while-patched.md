# Ticket: Drop the case of a protocol crate that may be published while async-snmp is patched

## What to build

`package_violations` in `crates/imedge-node/tests/architecture.rs` fails where a protocol crate may
be published while `[patch.crates-io]` names async-snmp. The test
`each_protocol_crate_carries_its_licence_and_notices` hands it `async_snmp_patched` of the
workspace's manifest. Since the move to the release,
`async_snmp_is_built_from_its_release_on_crates_io` fails on every patch entry of async-snmp that
`async_snmp_patched` reads. So the
case cannot fire on a tree whose structural tests pass, and it prevented nothing since the
revision of 2026-12-22: no crate was ever made publishable.

The *Enforcement* of the ADR on the protocol crates under MIT listed the case, so it stayed until
ticket 02 of this revision restated that ADR (NUC-decisions-cite-tests §2). This ticket then
removes the parameter `patched`, the case, and its fixture in
`a_protocol_crate_without_its_licence_or_notices_is_found`.
If the restated ADR keeps a rule on publication, this ticket instead holds that rule as the ADR
words it.

The restated ADR is OPS-protocol-crates-here-unpublished, and it keeps one: each protocol crate
keeps `publish = false` until the move. Its *Enforcement* lists "a protocol crate may be
published". The maintainer decided on 2026-12-31 that this ticket adds that case. So
`package_violations` names every protocol crate that may be published, whatever the manifest
patches. The ticket lands with the acceptance of the successors of ticket 02, before or in the
same change, so that the accepted *Enforcement* names no failure a test lacks. The same change
updates two comments that still name the copy: the duplicate socket per notification receiver
in `crates/imedge-adapter-snmp/src/traps.rs`, and "while async-snmp is patched" in
`crates/imedge-node/tests/architecture.rs`.

## Acceptance criteria

- [ ] Given the tree after the change, when the structural tests run, then they pass, and
      `package_violations` reads no manifest.
- [ ] Given a protocol crate whose manifest lets it be published, when `package_violations`
      reads it, then it names that crate, with no patch of async-snmp in the workspace; the case
      fails on today's code.
- [ ] Given the restated ADR, when its *Enforcement* is set against the cases of
      `a_protocol_crate_without_its_licence_or_notices_is_found`, then each case it lists has a
      case in the test, and the test has no case that the ADR does not list.

## Read first

- Touches: `crates/imedge-node/tests/architecture.rs` (`package_violations`,
  `each_protocol_crate_carries_its_licence_and_notices`,
  `a_protocol_crate_without_its_licence_or_notices_is_found`).
- OPS-protocol-crates-here-unpublished as ticket 02 leaves it, its clause 3 and its *Enforcement*.

## Blocked by

- docs/plan/revision-2026-12-30/02-the-adrs-the-copy-ended-are-restated.md

## Mode

unattended

Review: shared. It touches none of the parts OPS-claude-code-splits-reviews §8 names.

- **A test decides it:** the structural tests, held against the restated *Enforcement*.
- **Isolated:** one structural test. A wrong result costs one revert.
- **The harness:** it touches nothing the maintainer keeps, and it is one ticket of the cap.
- **Noticed and undone:** a case that the ADR lists and the test lacks shows in the review against
  the *Enforcement*; the revert undoes it.
- **The stop:** the session hands off when the restated ADR leaves open whether a rule on
  publication stays.
