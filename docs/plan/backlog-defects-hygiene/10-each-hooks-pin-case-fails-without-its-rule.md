# Ticket: Each case of the hooks pin fixture fails without the rule it names

## What to build

The case "a '#' inside a string starts no comment" of `scripts/fixtures/check-hooks.txt` writes
`rules = [<rules>, "docs/x#y"] # a comment`. A copy of `scripts/check-hooks.sh` whose reader of
`nuc.toml` takes every `#` for the start of a comment, inside a string or not, still passes it:
the cut leaves every hook/ rule in its quotes before the `#`. The hand-mutation of ticket 01 of
the revision of 2026-11-18 found it, and found that no case writes the blob list with CRLF line
endings, which the reader strips. This ticket takes up the backlog entry
`hooks-pin-check-hash-in-string-case-holds-without-the-rule`, which the commit that filed it
deleted.

By the maintainer's decision of 2026-12-11 only the project's fixture changes.
`scripts/check-hooks.sh` and `scripts/test-check-hooks.sh` are shipped by the template; a change
there is a template finding, not an edit.

- The case of the `#` inside a string puts the string before the hook/ rules, as `rules =
  ["docs/x#y", <rules>]`, so that a reader cutting at every `#` loses the hook/ rules and fails.
- A new case writes the blob list `.githooks/nuc.blobs` with CRLF line endings, by the step
  `autocrlf`, and passes.

## Acceptance criteria

- [ ] Given the fixture, when `scripts/test-check-hooks.sh` runs, then every case passes.
- [ ] Given a copy of `scripts/check-hooks.sh` whose awk reader cuts each line of `nuc.toml` at its
      first `#`, when the self-test runs against it, then the case of the `#` inside a string
      fails. The hand-off names the mutant and its run; the copy is not tracked.
- [ ] Given a copy of the check that does not strip a carriage return from the blob list, when the
      self-test runs against it, then the new case fails.

## Read first

- Touches: `scripts/fixtures/check-hooks.txt` (the case of the `#` inside a string, a case of the
  blob list with CRLF).
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md),
  [NUC-hooks-run-nuc](../../adr/NUC-hooks-run-nuc.md),
  [NUC-template-learns-from-projects](../../adr/NUC-template-learns-from-projects.md) (the check
  is the template's).
- The fixture's own header, its format and its steps.
- The seam: `scripts/test-check-hooks.sh` with the fixture.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The self-test decides criterion 1; two hand-made mutants decide criteria 2 and 3.
- The scope is one fixture of the project; a wrong result costs one revert.
- It touches no file the template ships and nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) names, and fits
  under the cap of clause 6.
- A wrong result shows as a red hooks pin self-test, or a mutant that still passes; the revert
  undoes it.
- Stop: when a case needs a step the self-test does not know, the session records a finding in
  the backlog and hands off. The project's `scripts/test-check-hooks.sh` already differs from the
  template's, so the finding names whether the step is missing from the template's lines.
