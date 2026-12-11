# Ticket: The benchmark tests cite the recorded hub run by a commit main holds

## What to build

The comment above `RECORDED_BOOT` in `bench/test_analysis.py` names the Rust hub of the recorded
window of 2026-12-01 by the short SHA of the commit it was built from. A rebase rewrote that commit
before ticket 05 of the hub merged; no branch holds it, and git drops it once no reflog keeps it.
Its subject was "fix(bench): each change source links from a loopback address of its own", folded
into `bc9847e6` ("feat(hub): ticket 05 of the hub, the Rust hub above the PHP hub's changes per
second") on `main`. The check of cited commits reads Markdown under `docs/` only, so it does not
see the comment. This ticket takes up the backlog entry `bench-records-cite-a-rewritten-commit`,
which the commit that filed it deleted.

By the maintainer's decision of 2026-12-11 the fix is the entry's: the comment cites the run's
commit by its subject and by `bc9847e6`, the commit of `main` that holds it. The evidence of
`RECORDED_HUB`, the program's name with the same SHA, stays as the run wrote it, and the comment
says that this name is the rewritten commit's.

## Acceptance criteria

- [ ] Given the comment above `RECORDED_BOOT`, when it is read, then each commit it cites is an
      ancestor of `main` (`git merge-base --is-ancestor`), and it names the rewritten commit's
      subject.
- [ ] Given `RECORDED_HUB`, when the ticket lands, then its values are unchanged, and the tests of
      `bench/test_analysis.py` pass.

## Read first

- Touches: `bench/test_analysis.py` (the comment before `RECORDED_BOOT`).
- `docs/CONVENTIONS.md`: *A figure is measured*.
- The seam: the benchmark's own tests, as the build check or `python3 -m unittest` runs them.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- `git merge-base --is-ancestor` and the benchmark's tests decide the criteria.
- The scope is one comment; a wrong result costs one revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) names, and fits
  under the cap of clause 6.
- A wrong result shows as a cited commit that `main` does not hold; the revert undoes it.
- Stop: none beyond the criteria; a test that fails on a comment hands off with its output.
