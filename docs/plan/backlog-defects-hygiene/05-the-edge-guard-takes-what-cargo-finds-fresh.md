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

- **Where the guard refuses a program cargo found fresh (the cargo branch)**, the guard judges
  freshness by what cargo itself decides, not by file mtimes. It runs the cargo that runs the
  test, by the variable `CARGO` that cargo sets for a test process, not a `cargo` from `PATH`, so
  that no other toolchain rebuilds `target/debug/imedge`. It runs `$CARGO build -p imedge-node
  --locked --message-format=json` once per test process and takes the executable of `imedge`
  that cargo names. Where cargo fails, the guard panics with cargo's error and names `cargo build
  -p imedge-node`. `edge_refusal`, `newer_than`, and the mtime comparison go. Their test,
  `the_edge_program_is_refused_where_a_source_changed_after_its_build` of
  `crates/imedge-hub/tests/enrollment.rs`, goes with them, and a test of the new guard replaces
  it (criterion 4); the hand-off names the replacement for the sensor of kept tests.
- **Where it does not (the mtime branch)**, a test beside the existing one pins that the guard
  accepts the program in both cases, and the guard stays.

Under `cargo test --workspace`, cargo builds `target/debug/imedge` with the features the
workspace unifies, the features of dev-dependencies included, and more so once ticket 08 adds
features `testing`. A guard on the cargo branch then links it again with the edge's own
features. That is correct, but the steps of a run may run different programs; the comment of the
guard says so.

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
- [ ] On the cargo branch: given a hub test that asks the guard for the edge's program, when it
      runs, then the guard returns an executable whose `--help` exits 0. Runs of this
      test named in the hand-off decide criteria 2 and 3: one after a touch of `Cargo.lock`, and
      one after an edit of a source of `imedge-node` in a scratch copy of the tree. The test
      changes no file of the workspace.
- [ ] On the cargo branch: given the guard's test of mtimes, when the ticket lands, then the test
      of criterion 4 stands in its place, and the commit names the removal and its replacement.
- [ ] Given the build check's self-test, when it runs, then it passes, with its tables changed
      where a step's line changed.

## Read first

- Touches: `crates/imedge-hub/tests/common/mod.rs` (`edge_program`, `edge_refusal`,
  `edge_crates`, `newer_than`), `crates/imedge-hub/tests/enrollment.rs`
  (`the_edge_program_is_refused_where_a_source_changed_after_its_build` from line 794, and its
  replacement on the cargo branch), `scripts/check-build.sh` (`edge_program`, the step "Tests of
  each role"), `scripts/test-check-build.sh` where a step's line changes.
- [OPS-cargo-tests-name-all-failures](../../adr/OPS-cargo-tests-name-all-failures.md),
  [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md),
  [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md).
- `docs/CONVENTIONS.md`: *A figure is measured*, *A test process forks while it holds nothing a
  child keeps*.
- The seam: on the mtime branch, the guard's function with a program and sources in a temporary
  tree, as the existing test does. On the cargo branch, a hub test that asks the guard
  (criterion 4), run after a touch of `Cargo.lock` and after a source edit in a scratch copy. The
  hub tests that run the edge's program, such as those of `crates/imedge-hub/tests/switch.rs`,
  hold that nothing else broke.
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
- Stop: the session hands off with the finding when a hub test that asks cargo has not ended
  after 10 minutes, which is taken as a deadlock on cargo's lock; when the measurements take more
  than an hour; or when the cause lies in `scripts/check-all.sh`, which the template ships. The
  project's copy of that file differs from the template's, so a finding there names whether the
  cause lies in the template's lines or the project's.
