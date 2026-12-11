# Ticket: The full check sees a test that checks nothing

## What to build

A test that needs a tool and finds it missing prints "<tool> is not installed: this test checks
nothing" and passes, outside CI. Cargo shows the output of a passing test to nobody, so the full
check passes without a word, also where the tool is installed and the test only failed to find
it, such as `mariadbd` under `/usr/sbin` on a `PATH` without it. By the maintainer's decision of
2026-12-11 (decision 10, no backlog entry), the full check fails where the tool the test needs is
installed, and reports the test otherwise.

The full check's runner, `scripts/check-all.sh`, is shipped by the template; this ticket does not
touch it. The project's build check, which the runner calls for the step "Build, test, and lint",
carries it:

- The steps "Tests" and "Tests of each role" keep the output of passing tests (libtest's
  `--show-output`) in a log of the run, not on the terminal, and read each line that ends in
  "this test checks nothing".
- A line "<tool> is not installed: …" or "<tool>, <tool>, or <tool> is not installed: …" names
  its tools. Where the build check finds one of them on the `PATH` or under `/usr/sbin` or
  `/sbin`, the step fails and names the test and the tool.
- Every other such line, a missing tool included, the step reports by test and notice on a line
  of its own, and passes.
- A test whose notice names a tool in another form changes the notice to the form above.

## Acceptance criteria

- [ ] Given a stand-in for cargo that prints the notice of a tool the machine has, when the build
      check's test step runs, then it fails and names the test and the tool.
- [ ] Given a stand-in that prints the notice of a tool the machine lacks, or a notice of another
      kind such as `sudo -n`, when the step runs, then it passes and reports the test and the
      notice.
- [ ] Given a stand-in that prints no notice, when the step runs, then it passes and reports
      nothing.
- [ ] Given the Dev Container, which has every tool the tests name, when the build check runs,
      then no test reports a missing tool.

## Read first

- Touches: `scripts/check-build.sh` (`step`, `role_test`, the steps "Tests" and "Tests of each
  role"), `scripts/test-check-build.sh` with its own cargo, `scripts/fixtures/check-build.txt`
  where a case joins it; the notices where their form changes:
  `crates/imedge-adapter-php-mysql/src/testing.rs`, `crates/imedge-hub/tests/common/processes.rs`,
  and the tests under `crates/*/tests/` that print "this test checks nothing".
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md),
  [OPS-cargo-tests-name-all-failures](../../adr/OPS-cargo-tests-name-all-failures.md),
  [NUC-template-learns-from-projects](../../adr/NUC-template-learns-from-projects.md) (the
  runner is the template's).
- The golden path: how the build check's self-test stands in for cargo today.
- Order: after ticket 02, the notices of `crates/imedge-hub/tests/common/processes.rs`; after ticket
  05, both touch `scripts/check-build.sh`.

## Blocked by

- docs/plan/backlog-defects-hygiene/02-the-database-poll-test-holds-under-load.md
- docs/plan/backlog-defects-hygiene/05-the-edge-guard-takes-what-cargo-finds-fresh.md

## Mode

unattended:

- The build check's self-test decides criteria 1 to 3; a run of the build check in the Dev
  Container decides criterion 4.
- The scope is the project's build check and the form of the notices; a wrong result costs one
  revert.
- It touches no file the template ships and nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) names, and fits
  under the cap of clause 6.
- A wrong result shows as a red build check on a tree whose tests all ran, or as a notice it
  missed; the revert undoes it.
- Stop: when the build check cannot see the notices without a change of `scripts/check-all.sh`,
  the session records a template finding in the backlog and hands off.
