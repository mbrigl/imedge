# Ticket: The hub's tests take the edge's program that cargo finds fresh

## What to build

The guard of the hub's tests, `edge_refusal` in `crates/imedge-hub/tests/common/mod.rs`, refuses
`target/debug/imedge` where the workspace's `Cargo.toml` or `Cargo.lock`, or a source of an edge
crate, has an mtime newer than the program. Cargo links a fresh build of the edge to that path and
keeps the mtime of the build that made it, as ticket 06 of revision-2026-12-10 measured. So a
rebase onto a `main` whose `Cargo.lock` changed only for a crate the edge does not use may leave
the edge fresh while the guard refuses it on every run until a `cargo clean`; a touch of those
files without a change of content may do the same. This ticket takes up the backlog entry
`edge-program-guard-refuses-a-fresh-build-after-a-lockfile-change`, which the commit that filed
it deleted.

By the maintainer's decision of 2026-12-11 the session measures first, on a scratch copy of the
tree: a change of `Cargo.lock` for a crate the edge does not use, then a touch of `Cargo.lock`,
each followed by `cargo build -p imedge-node --locked` and a run of a hub test that runs the
edge's program. The hand-off names the result of each.

- **Where the guard refuses a program cargo found fresh**, the guard judges freshness by what
  cargo itself decides, not by file mtimes: it asks cargo for the edge's program (`cargo build -p
  imedge-node --locked --message-format=json`) and takes the executable of `imedge` that cargo
  names, once per test process. Where cargo fails, the guard panics with cargo's error and names
  `cargo build -p imedge-node`. `newer_than` and the mtime comparison go.
- **Where it does not**, a test pins that the guard accepts the program in both cases, and the
  guard stays.

The step of the build check that builds the edge's program before the hub's tests stays, and its
comment says which of the two holds.

## Acceptance criteria

- [ ] Given the two measurements, when the session has made them, then the hand-off names their
      results before any change.
- [ ] Given a `Cargo.lock` changed for a crate the edge does not use, or touched, and a build of
      the edge since, when a hub test runs the edge's program, then it runs without a `cargo
      clean`.
- [ ] Given a source of `imedge-node` whose content changed and no build since, when the hub's
      tests run alone, then each test runs a program built from the changed source, or the guard
      refuses and names `cargo build -p imedge-node`.
- [ ] Given the build check's self-test, when it runs, then it passes, with its tables changed
      where a step's line changed.

## Read first

- Touches: `crates/imedge-hub/tests/common/mod.rs` (`edge_program`, `edge_refusal`,
  `edge_crates`, `newer_than`), `scripts/check-build.sh` (`edge_program`, the step "Tests of each
  role"), `scripts/test-check-build.sh` where a step's line changes.
- [OPS-cargo-tests-name-all-failures](../../adr/OPS-cargo-tests-name-all-failures.md),
  [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md),
  [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md).
- `docs/CONVENTIONS.md`: *A figure is measured*, *A test process forks while it holds nothing a
  child keeps*.
- The seam: the guard's function with a program and sources in a temporary tree; the hub tests
  that run the edge's program, such as those of `crates/imedge-hub/tests/switch.rs`.
- Order: after ticket 02, both touch `crates/imedge-hub/tests/common/`.

## Blocked by

- docs/plan/backlog-defects-hygiene/02-the-database-poll-test-holds-under-load.md

## Mode

unattended:

- The measurements, the guard's tests, and the build check's self-test decide the criteria.
- The scope is the hub tests' guard and one step of the build check; a wrong result costs one
  revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) names, and fits
  under the cap of clause 6.
- A wrong result shows as a hub test refusing a fresh program again, or running a stale one; the
  revert undoes it.
- Stop: when asking cargo from a test deadlocks on cargo's lock or the cause lies in
  `scripts/check-all.sh`, which the template ships, the session hands off with the finding.
