# Ticket: The domain's build holds no path of a worktree

## What to build

The build script of `imedge-domain` embeds every scenario definition and device profile by
`include_str!` of its canonical absolute path (`crates/imedge-domain/build.rs`, `embedded`). A
target directory shared by several worktrees keeps that output after a worktree is removed, and the
next build from another worktree fails until `cargo clean -p imedge-domain` runs. Seven of the nine
reviews of the mesh-hardening tickets had to clean it first (`.scratch/review-mesh-hardening-0*.md`,
the cost of the work in scope).

The embedded definitions no longer depend on the path of the worktree that built them, by writing
their text into `OUT_DIR` and embedding it from there, so that a shared target directory builds from
any worktree. The build still refuses a definition with an error (ARC-protocol-neutral-scenarios
clause 5) and still rebuilds when a definition changes. Naming the files relative to
`CARGO_MANIFEST_DIR` does not do: `IMEDGE_SCENARIOS_DIR` and `IMEDGE_PROFILES_DIR` name directories
outside the tree, and the tests `crates/imedge-domain/tests/profiles.rs` and `definitions.rs` build
the crate with them into a nested target directory under `CARGO_TARGET_TMPDIR`, which went stale the
same way in review 05c.

## Acceptance criteria

- [ ] Given a target directory that built the workspace from a worktree since removed, when the
      workspace builds from another worktree into it, then the build passes without a clean, and a
      self-test of the build script or a test of the domain holds that.
- [ ] Given a changed scenario definition, when the workspace builds, then the catalogue holds the
      change, and a definition with an error still fails the build, naming it.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-domain/build.rs`, `crates/imedge-domain/src/scenario.rs`,
  `crates/imedge-domain/src/profile.rs`, `crates/imedge-domain/tests/profiles.rs`,
  `crates/imedge-domain/tests/definitions.rs`, `scripts/check-build.sh`,
  `scripts/test-check-build.sh`
- ARC-protocol-neutral-scenarios clause 5 and its *Enforcement*; OPS-rust-stable-cargo, *Decision*.

## Blocked by

- None (can start immediately)

## Mode

unattended: the self-test and the suite decide it, and one revert undoes it; it touches no peer link
or credential. A build that still depends on the path fails the first criterion's test. Stop and
hand off when the test of the first criterion needs a second worktree that the check cannot create
in the Dev Container.
