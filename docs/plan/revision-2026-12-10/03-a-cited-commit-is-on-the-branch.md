# Ticket: A check fails on a document that cites a commit the branch does not hold

## What to build

An accepted ADR may not change
([NUC-decisions-are-proposed-then-accepted §6](../../adr/NUC-decisions-are-proposed-then-accepted.md)).
In takeover-hardening, SEC-tokens-name-node-until-switch cited ticket 05 by the commit that added
it. A rebase of the `feat/` branch then rewrote that commit, and the ADR cited a SHA that no branch
held. Round 2 of the whole-branch review found it as its one must-fix; after the merge nothing
would have kept that object reachable. The fix cited the commit by its subject. Every fixup that
the branch folded into an earlier commit rewrote every SHA after it, three times in that branch.

A backlog entry on `main` cites such a commit already (criterion 1). No check reads the SHAs
a document cites. This ticket adds one: it takes each word of 7 to 40
hexadecimal digits in the tracked Markdown under `docs/`, keeps those that name a commit object
the repository holds (`git cat-file -t`), and fails where such a commit is no ancestor of `HEAD`.
A word that names no object, such as a SHA of another repository or part of a UUID, passes, since
the check cannot tell it from a SHA. A shallow clone in CI resolves few objects, so the check
binds mostly in the local hooks; the hand-off says so.

## Acceptance criteria

- [ ] Given the tree at the ticket's base, when the check runs, then it names the citation of a
      commit that no ancestor holds: `4ca4748` of
      `docs/backlog/hub-mysql-mode-throughput-never-measured.md`, and the same SHA in this
      criterion, which goes with the ticket's file. The entry cites it by what survives a rebase,
      such as the commit's subject or the merged commit it became, and the check then passes.
      (Another backlog entry cited two such commits until this revision deleted it for ticket 06.)
- [ ] Given a document under `docs/` that cites a commit of a branch that `HEAD` does not hold,
      when the check runs, then it fails and names the file, the line, and the SHA.
- [ ] Given a document that cites an ancestor of `HEAD`, a word of hex digits that names no
      object, or a blob's SHA, when the check runs, then it passes.
- [ ] Given the check's cases, when its self-test runs, then it reads them from a table, as the
      convention *A check's cases are a table* says.
- [ ] Given `scripts/check-all.sh`, when it runs, then it runs the check.

## Read first

- Touches: a new check under `scripts/` with its table under `scripts/fixtures/` and its
  self-test, two `run` lines in `scripts/check-all.sh` (the check and its self-test), and the
  two matching steps in `.github/workflows/checks.yml`, which `docs/check-lists` keeps in step.
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md);
  [NUC-decisions-are-proposed-then-accepted §6](../../adr/NUC-decisions-are-proposed-then-accepted.md).
- `docs/CONVENTIONS.md`: *A check's cases are a table*, *A self-test asserts what it builds*.
- Ticket 03 of the revision of 2026-12-09 (`check-workflow-shell.sh`, its commit
  "ci(workflows): every run step runs with pipefail, and a check holds it"), for how a project
  check joins both lists.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The self-test decides every criterion.
- The scope is one new check; a wrong result costs one revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) keeps with the
  human, and fits under the cap of clause 6.
- A wrong result shows as a red check-all on a tree that cites only reachable commits; the revert
  undoes it.
- Stop: when the check finds a citation on `main` that no ancestor holds, the session hands the
  list to the human instead of editing an accepted ADR. The lines that join the check to
  `scripts/check-all.sh` and `.github/workflows/checks.yml`, as ticket 03 of the revision of
  2026-12-09 added them, are no stop; any other change to those files, which the template ships,
  is.
