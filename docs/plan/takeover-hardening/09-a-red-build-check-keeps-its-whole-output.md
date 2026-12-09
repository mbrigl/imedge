# Ticket: A red build check names every failing test and keeps its whole output

## What to build

On 2026-11-30 the pre-push hook refused a push: `scripts/check-all.sh --changed` reported
"FAILED: Build, test, and lint". The session kept only the last four lines of the hook's output,
so the failing step and test are unknown, and a search of an hour did not reproduce it. Two causes
make the next such failure as mute, verified at 4202ab3f:

- The step "Tests" of `scripts/check-build.sh` runs `cargo test --workspace --locked`, which stops
  at the first failing test binary, and so do the tests of each role.
- Nothing keeps the output of a check run. The hook prints it to a terminal, which a session may
  cut. The hook is pinned to a release of nuc-tools (`.githooks/nuc.blobs`), so the project does
  not change it.

After this ticket, `scripts/check-build.sh` runs its tests with `--no-fail-fast`, so a run names
every failing test. It also writes the whole output of each failing step to a log under
`.scratch/`, which git ignores, and names the log in its last line. A run from the hook, from
`scripts/check-all.sh`, or by hand does the same.

## Acceptance criteria

- [ ] Given two test binaries that each hold a failing test, when the step "Tests" runs, then both
      failing tests are named in its output.
- [ ] Given a step of `scripts/check-build.sh` that fails, when the check ends, then its last line
      names a log under `.scratch/` that holds the whole output of that step, and the check
      still exits non-zero.
- [ ] Given a run in which every step passes, when the check ends, then it leaves no log of a
      failure behind.
- [ ] Given the self-test of the check, when it runs, then it holds both behaviours, with its
      cases in the check's table (convention *A check's cases are a table*).

## Read first

- Touches: `scripts/check-build.sh`, `scripts/test-check-build.sh`,
  `scripts/fixtures/check-build*.txt`.
- `docs/CONVENTIONS.md`: *A check's cases are a table*; the README's **Build, Test & Run**.
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md) and
  [OPS-rust-stable-cargo](../../adr/OPS-rust-stable-cargo.md), *Decision*.
- Seam: `scripts/test-check-build.sh`.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The self-test of the check decides every criterion.
- The scope is one check script and its self-test; a wrong result costs one revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) names. It fits
  under the cap of [OPS-claude-code-human-merges §6](../../adr/OPS-claude-code-human-merges.md).
- A wrong result shows as a red self-test or a check that no longer fails; the revert undoes it.
- Stop: when the log needs a change to `scripts/check-all.sh` or to a hook that the template or
  nuc-tools owns, the session hands off instead.
