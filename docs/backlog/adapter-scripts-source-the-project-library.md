# The project's adapter scripts source scripts/lib/, not the library of clause 6

**Observed.** NUC-checks-run-by-nuc §6 binds every script `.github/scripts/*.sh` to source the
floor of the library first, and the library is `.agents/lib/`. The project's own scripts of the
adapter, `check-width.sh`, `check-workflow-shell.sh`, `test-check-width.sh`,
`test-check-workflow-shell.sh`, and `test-action-refs.sh`, source the copies under `scripts/lib/`
instead. Those copies stop below bash 4.4 just as the template's do, so the scripts differ from
the clause by its letter only. A switch to `.agents/lib/` costs more than its wording, though:
`scripts/lib/own.sh` takes a script outside `scripts/` that sources `.agents/lib/` for the
template's, so the project's ShellCheck and shell rules would read those scripts no longer, and
`scripts/lib/check.sh` has no counterpart under `.agents/lib/`. The review of the cleanup of the
project's scripts found it on 2026-12-27.

**Where.** The five scripts of `.github/scripts/` named above, `scripts/lib/own.sh`
(`template_script`), and the paragraph of `CONTRIBUTING.md` on the project's own scripts.

**What decides it.** The maintainer chooses one:

- the five scripts source `.agents/lib/`, and `scripts/lib/own.sh` tells the project's adapter
  scripts from the template's by another mark than the library they source;
- the scripts move to `scripts/`, outside the paths of clause 6, as its Latitude allows, and
  `nuc.toml` and the workflows name their new paths;
- a project ADR narrows NUC-checks-run-by-nuc §6 for them.
