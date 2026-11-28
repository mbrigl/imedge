# The template's CI assumes no toolchain in the docs job and one ShellCheck release

A finding about the template (NUC-template-learns-from-projects §1), for the next design revision
to draft.

**Observed.** Two defects kept `checks.yml` red on `main` from 2026-11-25 on:

- The template runs `scripts/test-normalize-remap.sh` in the docs job. That self-test runs every
  other self-test again on a moved copy of the tree, the project's toolchain self-test among
  them. Here `scripts/test-check-build.sh` needs the Rust toolchain and cargo-deny, which the
  docs job lacks, so the docs job failed. Every derived project with a toolchain self-test meets
  the same red docs job. This project moved the step into its build job, which installs the
  toolchain, and installs nuc there.
- ShellCheck 0.11.0 of the runner image reports a function run only indirectly as SC2329, where
  0.10.0 of the Dev Container reports SC2317. A disable that named only SC2317 passed locally and
  failed the shell job. A rule of `scripts/check-shell.sh` that holds each disable of SC2317 to
  name SC2329 too would have caught it locally.

**Where.** The docs job of `.github/workflows/checks.yml`; `scripts/test-normalize-remap.sh`, the
case "passes after a cycle of the real tree"; `scripts/check-shell.sh`.

Drafted: 2026-11-28
