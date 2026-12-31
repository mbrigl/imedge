# Ticket: The release check reads the manifest and the lock file with a TOML parser

## What to build

The test `async_snmp_is_built_from_its_release_on_crates_io` of
`crates/imedge-node/tests/architecture.rs` holds clauses 1 and 2 of
[OPS-async-snmp-from-its-release](../../adr/OPS-async-snmp-from-its-release.md). It reads
`Cargo.toml` and `Cargo.lock` by matching lines: `async_snmp_patched` scans sections and keys, and
`locked_async_snmp` splits the lock file at `[[package]]`. `scripts/check-outside-consumer.sh`
reads the outside workspace's lock file with `grep -A2` for the same source line.

The line matchers took two rounds of the branch's shared review to reach their present form. Round
1 found that a quoted key, `[patch.crates-io.async-snmp]`, a pre-release, and a second lock entry
were misjudged, and 240f2f95 fixed them. Round 2 found that a dotted key (`async-snmp.path = …`) and
a section header with a trailing comment are still misjudged. Neither stands in today's manifest,
so the review left them. `imedge-node` depends on `toml` already, and the structural test reads
`cargo metadata` already for the protocol crates.

This ticket reads the manifest and the lock file with `toml`, or reads the source of the resolved
`async-snmp` package from `cargo metadata`, as the session judges. The test then judges a key in
any form TOML allows. The cases of
`a_copy_a_patch_or_an_older_release_of_async_snmp_is_found` stay, and the two cases of round 2 join
them. The script keeps its `grep` where the session finds no simpler reader in bash, and says why
in the hand-off.

## Acceptance criteria

- [ ] Given today's tree, when the structural tests run, then
      `async_snmp_is_built_from_its_release_on_crates_io` passes.
- [ ] Given a manifest whose `[patch.crates-io]` holds `async-snmp.path = "vendor/async-snmp"`,
      when `release_violations` reads it, then it names the patch; the case fails on today's code.
- [ ] Given a manifest whose section header reads `[patch.crates-io] # local`, followed by
      `async-snmp = { path = "x" }`, when `release_violations` reads it, then it names the patch;
      the case fails on today's code.
- [ ] Given each case `a_copy_a_patch_or_an_older_release_of_async_snmp_is_found` holds today, when
      it runs on the new reader, then it expects the same findings.

## Read first

- Touches: `crates/imedge-node/tests/architecture.rs` (`async_snmp_patched`,
  `locked_async_snmp`, `release_violations` and their two tests), and
  `scripts/check-outside-consumer.sh` with `scripts/test-check-outside-consumer.sh` where the
  session changes the script.
- OPS-async-snmp-from-its-release §1, OPS-async-snmp-from-its-release §2, and the *Enforcement* of
  [OPS-async-snmp-from-its-release](../../adr/OPS-async-snmp-from-its-release.md).
- `docs/CONVENTIONS.md`: *A check's cases are a table*, *Pure utility crates*.
- The review findings: the hand-off commit of pull request #77, section *Review*, shared review
  rounds 1 and 2.

## Blocked by

- None (can start immediately)

## Mode

unattended

Review: shared. It touches none of the parts OPS-claude-code-splits-reviews §8 names.

- **A test decides it:** each criterion is a case of the structural test.
- **Isolated:** one structural test, and the script where it changes. A wrong result costs one
  revert.
- **The harness:** it touches nothing the maintainer keeps, and it is one ticket of the cap.
- **Noticed and undone:** a case that expects other findings fails; the revert undoes it. The two
  new cases, each seen to fail on today's code, prove it right.
- **The stop:** the session hands off when the parser would need a new dependency of
  `imedge-node`, or when `cargo metadata` cannot tell a patched package from the release.
