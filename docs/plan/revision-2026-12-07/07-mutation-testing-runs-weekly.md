# Ticket: Mutation testing with cargo-mutants runs weekly, as OPS-rust-stable-cargo §12 decides

## What to build

[OPS-rust-stable-cargo §12](../../adr/OPS-rust-stable-cargo.md) decides that mutation testing with
cargo-mutants runs weekly on a schedule. Its *Enforcement* says the clause is not yet enforced. No
workflow, script, or ticket runs it (the backlog entry `cargo-mutants-runs-nowhere`, found on
2026-11-27, which this ticket replaced; the entry is deleted).

The reviews of the hub plan show what that costs. A test that does not decide its claim was the
most frequent class of finding: tickets 02, 04, 05, 08, 09, 10, 11, 12, 14, 16, 17, 20, 21, 22, 24,
25, 26, and 27 each had one. In tickets 09, 14, 20, and 25 a mutant the reviewer or the author made
by hand survived. Sessions ran cargo-mutants by hand on single functions and kept the logs under
`.scratch/`, where nothing carries them on.

The ticket adds the weekly run:

- a job on the weekly `schedule` of `.github/workflows/checks.yml`, or a workflow of its own, runs
  cargo-mutants over the workspace with a time limit per mutant and keeps its report as an
  artifact;
- a script runs the same locally on the files a range of commits changed, so that a session runs
  it before a hand-off where the ticket asks for it;
- the *Enforcement* of OPS-rust-stable-cargo keeps its text, since an accepted ADR is not edited;
  the job names the clause it serves.

Whether a surviving mutant fails the run, and what the run costs on the runner, are the
maintainer's to decide from the first report.

## Acceptance criteria

- [ ] Given the workflow, when its schedule fires or it is started by hand, then cargo-mutants runs
      over the workspace and its report is kept.
- [ ] Given the local script and a range of commits, when it runs, then it mutates only the
      functions those commits changed and prints the survivors.
- [ ] Given a fixture of a function and a test that does not decide it, when the script runs on
      it, then it reports the surviving mutant.

## Read first

- Touches: `.github/workflows/checks.yml` or a new workflow, `scripts/` (a new script, its
  self-test and its table), `deny.toml` (read), `CONTRIBUTING.md` (the list of workflows),
  `README.md`
- [OPS-rust-stable-cargo](../../adr/OPS-rust-stable-cargo.md): header, *Decision*, *Enforcement*.
- [OPS-actions-by-major-tag](../../adr/OPS-actions-by-major-tag.md), for the actions the job uses.
- `docs/CONVENTIONS.md`: "A check's cases are a table".

## Blocked by

- None (can start immediately)

## Mode

with the human: the ticket adds a workflow, which runs on the project's account, and the maintainer
decides whether a survivor fails the run.
