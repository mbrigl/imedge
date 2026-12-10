# Ticket: The hub's tests find an edge binary as fresh as its sources after a rebase

## What to build

The hub's tests that run the edge's program find it by its place, `target/debug/imedge`, and
`edge_program` of `crates/imedge-hub/tests/common/mod.rs` refuses it where a source it is built
from has a newer mtime. During takeover-hardening, `scripts/check-all.sh` failed so four times:
at ticket 01, at ticket 08, and twice at the plan's commits. Each time two tests of
`crates/imedge-hub/tests/local_socket.rs` panicked in that guard, although the step "Build" had
run and printed "Compiling imedge-node". A rebase had given a source a new mtime without changing
its content. Each red run cost about 600 s, and a `cargo clean -p imedge-node` and a run of the
same length more. This ticket takes up the backlog entry of 2026-12-09,
`check-all-runs-hub-tests-on-a-stale-edge-binary`, which the commit that filed the ticket deleted;
its history holds the whole observation. In short: the step "Build" (`cargo build --workspace
--locked`) and the role step `cargo test -p imedge-node --no-run` each printed "Compiling
imedge-node", yet `target/debug/imedge` kept the mtime of the run before. A `cargo build -p
imedge-node` right after replaced it with another size, and the next run of check-all put the
older binary, with its old mtime, back in place.

The cause is not confirmed. One reading fits the sizes the entry measured (194,676,976 bytes
against 218,316,976): the step "Tests of each role" of `scripts/check-build.sh` builds
`imedge-node` with other features (`--no-default-features`, `--features=bench`), and cargo puts
each such build's binary at the same place. The step "Build" of the next run then finds the
default build fresh in `deps/` and puts it back with its old mtime. The session confirms or
refutes this first, by the mtimes and sizes of `target/debug/imedge` and of its copies in
`target/debug/deps/` after each step, and writes the finding into the hand-off.

The fix follows the cause. Options: the guard compares what the binary was built from, not
mtimes; the step before the hub's tests builds `cargo build -p imedge-node` last; or the role
step builds its other features into a target directory of its own. The session picks the
smallest that the cause admits and says why.

## Acceptance criteria

- [ ] Given the cause, when the session has confirmed it, then the hand-off names it with the
      measurements, before any fix.
- [ ] Given a tree in which a rebase touched the mtime of a source of `imedge-node` without
      changing its content, when `scripts/check-build.sh` runs, then the hub's tests that run
      `imedge` pass, without a `cargo clean`.
- [ ] Given a source of `imedge-node` whose content changed and no build of the edge since, when
      the hub's tests run alone, then the guard still refuses the binary and names
      `cargo build -p imedge-node`.

## Read first

- Touches: `crates/imedge-hub/tests/common/mod.rs` (`edge_program`, `edge_crates`, `newer_than`),
  `scripts/check-build.sh` (`role_tests`, the steps "Build" and "Tests of each role"),
  `scripts/test-check-build.sh` and its tables where the step order changes.
- [OPS-cargo-tests-name-all-failures](../../adr/OPS-cargo-tests-name-all-failures.md) (the steps
  of the build check), [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md) (the
  builds of each role), [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md).
- `docs/CONVENTIONS.md`: *A test process forks while it holds nothing a child keeps*, *A figure is
  measured*.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Tests and the self-test of the build check decide criteria 2 and 3; criterion 1 is a
  measurement the hand-off names.
- The scope is the hub's test guard and the build check's steps; a wrong result costs one revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) keeps with the
  human, and fits under the cap of clause 6.
- A wrong result shows as the red run again, or as a hub test on an edge binary older than its
  changed sources; the revert undoes it.
- Stop: when the cause lies in cargo or in `scripts/check-all.sh`, which the template ships, the
  session hands off with the finding instead of working around it.
