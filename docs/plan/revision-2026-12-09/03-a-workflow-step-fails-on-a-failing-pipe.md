# Ticket: A step of a workflow fails when a command inside a pipe fails

## What to build

A `run:` step of GitHub Actions without a `shell:` runs as `bash -e {0}`, without `pipefail`. So a
step such as `bash scripts/sensor-mutants.sh --list "$base" HEAD | tee list.txt` passes when the
sensor fails, since `tee` succeeds. The third review round of ticket 07 of the revision of
2026-12-07 found this as a must-fix in `.github/workflows/mutants.yml`. The cap of three review
rounds had been reached, and decision 69 of the maintainer applied the fix, a `set -o pipefail` in
that one step, without another round. The other steps still run without `pipefail`. No check
reads the shell of a workflow step. `checks.yml` holds a pipe as well: the step that writes the
arm64 sources pipes into `sudo tee`.

This ticket makes every `run:` step of `.github/workflows/` run with `pipefail`, either by
`defaults.run.shell: bash`, which GitHub runs as `bash --noprofile --norc -eo pipefail {0}`, or by
another means the session names. It adds a rule that fails on a workflow without it. The
session confirms what GitHub's documentation says of the default shell; it does not take it from
this ticket.

## Acceptance criteria

- [ ] Given the workflows of `.github/workflows/`, when the new rule runs, then it passes, and
      each `run:` step runs with `pipefail`.
- [ ] Given a workflow whose `run:` steps run without `pipefail`, when the rule runs, then it
      fails and names the workflow; the case is a row of the rule's table.
- [ ] Given a step that relied on a failing command inside a pipe passing, when the change lands,
      then that step handles the failure on purpose, and the hand-off names it.

## Read first

- Touches: `.github/workflows/checks.yml` and `.github/workflows/review-binding.yml` (both
  shipped by the template), `.github/workflows/mutants.yml`, and the check that takes the rule,
  with its self-test and table.
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md): header, *Decision*, *Enforcement*.
- `docs/CONVENTIONS.md`: *A check's cases are a table*.
- GitHub's documentation of `jobs.<job_id>.steps[*].shell` and `defaults.run`.

## Blocked by

- None (can start immediately)

## Mode

with the human: the template ships `.github/workflows/checks.yml` and
`.github/workflows/review-binding.yml` (both stand in the tag of v0.12.1). A `defaults.run.shell`
there changes files a take-up of the next release merges, as ticket 02 asks for the template's
scripts. The maintainer chooses whether the project changes those two files or only its own
`mutants.yml`, and in which check the rule stands.
