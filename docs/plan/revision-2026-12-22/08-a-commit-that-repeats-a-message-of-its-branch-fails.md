# Ticket: A check fails on a commit that repeats the message of another commit of its branch

## What to build

The commit that landed ticket 04 of the spec `protocol-crates` first carried the subject and
body of the commit before it, "fix(proto-snmp): take the findings of the review of 72eab66d". The
docs hook had refused the first attempt, and the retry took `-F .git/COMMIT_EDITMSG`, which still
held the previous commit's message. The review of ticket 04 sent it back as a must-fix, and the
maintainer had the commit reworded; on `main` it is 1058b715. The design revision reads a ticket
by its message ([NUC-design-is-revised §4](../../adr/NUC-design-is-revised.md)), so a wrong
message also hides a change from the count.

This ticket adds a check that fails on a commit, not a merge, whose subject and body equal those
of another commit of the same range, a fixup's `fixup!`, `squash!`, and `amend!` excluded. Its
range is the one `scripts/check-fixups.sh` reads on a pull request, and the branch above its base
in a local run. It is a project script `scripts/check-<name>.sh` with its self-test, in the lists
of [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md).

## Acceptance criteria

- [ ] Given a fixture branch whose two commits carry the same subject and body, when the check runs,
      then it fails naming the later commit; it is a case of the check's table.
- [ ] Given a fixture branch whose commits share only the subject, or whose second commit is a
      `fixup!` of the first, when the check runs, then it passes.
- [ ] Given the range of pull request #43 as it merged, when the check runs on it, then it passes;
      and given a copy of that range with 1058b715 under the message of the commit before it,
      then it fails.
- [ ] Given the check in `scripts/check-all.sh`, when `scripts/check-docs.sh` runs, then it passes
      on the rule `docs/check-lists`.

## Read first

- Touches: `scripts/check-<name>.sh`, `scripts/test-check-<name>.sh`, its table under
  `scripts/fixtures/`, `scripts/check-all.sh`, `docs/ARCHITECTURE.md` (the checks),
  `CONTRIBUTING.md` (the checks, if it lists them).
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md), and `scripts/check-fixups.sh` as the
  pattern of a check over a pull request's range.
- `docs/CONVENTIONS.md`: *A check's cases are a table*, *A self-test asserts what it builds*.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Its table decides its criteria.
- Its scope is one new script and its self-test, and a wrong result costs one revert.
- It touches nothing OPS-claude-code-human-merges keeps with the human.
- A wrong check shows in its cases, or as a refusal of an honest branch, which one revert undoes.
- The stop: where the range of a local run cannot be found without the host, the session leaves the
  local run to pass and hands off.
