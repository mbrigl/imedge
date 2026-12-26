# Two holds of v0.14.5 that no check of the project carries

**Observed.** The take-up of NUC v0.15.0 removed the template's shell lint. The project's check
`scripts/check-shell-rules.sh` ports its rules, but two holds of the old runner stay without a
check:

- `scripts/test-git-hooks.sh` of v0.14.5 held that `scripts/lib/bash.sh` clears the `GIT_*`
  variables a hook sets, through `unset $(git rev-parse --local-env-vars)`. The project's copy of
  `bash.sh` still does, and its comment still names that self-test. No test holds it: a change
  that drops the line passes every check.
- The table `Project ShellCheck` of `nuc.toml` lists the project's scripts by name. A new own
  script that no table lists is not linted by ShellCheck, and one that no `[[check]]` table runs
  is run on instruction only. The rule `docs/check-lists` reports nothing on a tree without the
  runner.

**Where.** `scripts/lib/bash.sh`, `nuc.toml`, and the scripts under `scripts/` and
`.github/scripts/`.

**Next.** Decide whether a self-test of `scripts/lib/bash.sh` holds the clearing of `GIT_*`, and
whether ShellCheck reads the project's own scripts from a list git gives, as
`scripts/check-shell-rules.sh` does, instead of by name.
