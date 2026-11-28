# Ticket: A dotted object identifier is parsed once

## What to build

Four functions of production code turn `1.3.6.1…` into arcs, each with its own rules for a leading
dot and an empty text: `FromStr for Oid` in `crates/imedge-app/src/snmp.rs`, `oid_arcs` in
`crates/imedge-domain/src/scenario/definition.rs` and
`crates/imedge-domain/src/profile/definition.rs` (byte-identical, since the build script includes
each file by `#[path]`), and `arcs` in `crates/imedge-domain/src/recorded_walk.rs`. A fifth copy
sits in the tests of `crates/imedge-app/src/plan.rs`. The whole-branch SNMP review of 2026-11-27
found it (lesser 4).

One function of the domain parses the dotted form, with one stated rule for a leading dot and an
empty text, and serves the build script and the crates alike, such as through a module both
definitions include. The others call it. Every text the copies accept today is accepted alike; where
two copies disagree, the ticket pins both answers in a test first and argues the one it keeps.

## Acceptance criteria

- [ ] Given the texts `1.3.6.1`, `.1.3.6.1`, the empty text, `1..3`, and `1.3.x`, when each former
      copy is asked, then a test pins its answer before the change.
- [ ] Given the tree after the change, when the one function is asked the same texts, then it gives
      the answers the test pinned, and the hand-off names each answer that changed and why.
- [ ] Given the tree, when `git grep -n 'fn oid_arcs\|fn arcs(text' -- 'crates/*/src'` runs, then it
      finds one definition.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-domain/src/scenario/definition.rs`,
  `crates/imedge-domain/src/profile/definition.rs`, `crates/imedge-domain/src/recorded_walk.rs`,
  `crates/imedge-domain/build.rs`, `crates/imedge-app/src/snmp.rs`, `crates/imedge-app/src/plan.rs`
- ARC-protocol-neutral-scenarios, *Decision* and *Enforcement* (clause 5: the build refuses a
  definition with an error).

## Blocked by

- docs/plan/revision-2026-11-28/13-the-domain-build-holds-no-path-of-a-worktree.md

## Mode

unattended: the pinning tests decide it, and one revert undoes it. A changed parse shows in the
pinning test and in the build of the scenario catalogue. Stop and hand off when two copies disagree
on a text a scenario definition, a profile, or a recorded walk of the tree holds.
