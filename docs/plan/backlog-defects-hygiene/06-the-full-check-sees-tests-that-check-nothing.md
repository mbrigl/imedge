# Ticket: The full check sees a test that checks nothing

## What to build

A test that needs a tool and finds it missing prints "<tool> is not installed: this test checks
nothing" and passes, outside CI. Cargo shows the output of a passing test to nobody, so the full
check passes without a word, also where the tools are installed and the test's own lookup
missed one. By the maintainer's decision of 2026-12-11 (decision 10, no backlog entry), the full
check fails where the tools the test needs are installed, and reports the test otherwise.

The full check's runner, `scripts/check-all.sh`, is a path the template ships; this ticket does
not touch it. The project's copy already differs from the template's by its own steps. The
project's build check, which the runner calls for the step "Build, test, and lint", carries it:

- The steps "Tests" and "Tests of each role" keep the output of passing tests (libtest's
  `--show-output`) in a log of the run, not on the terminal, and read each line that ends in
  "this test checks nothing".
- A line "<tool> is not installed: …", "<tool> or <tool> is not installed: …", or "<tool>,
  <tool>, or <tool> is not installed: …" names its tools. Such a notice is a disjunction: the
  test needs every tool it names, and prints the notice where one is missing. Where the build
  check finds every tool the notice names on the `PATH` or under `/usr/sbin` or `/sbin`, the step
  fails and names the test and the tools. Where it misses one of them, the line is reported, as
  below.
- Every other such line, a missing tool included, the step reports by test and notice on a line
  of its own, and passes.
- A test whose notice names a tool in another form changes the notice to the form above.

## Acceptance criteria

- [ ] Given a stand-in for cargo that prints the notice of a tool the machine has, when the build
      check's test step runs, then it fails and names the test and the tool.
- [ ] Given a stand-in that prints a notice naming two tools, one the machine has and one it
      lacks, when the step runs, then it passes and reports the test and the notice.
- [ ] Given a stand-in that prints a notice naming two tools the machine has, when the step runs,
      then it fails and names the test and both tools.
- [ ] Given a stand-in that prints the notice of a tool the machine lacks, or a notice of another
      kind such as `sudo -n`, when the step runs, then it passes and reports the test and the
      notice.
- [ ] Given a stand-in that prints no notice, when the step runs, then it passes and reports
      nothing.
- [ ] Given the Dev Container with the tools its setup installs (MariaDB, rrdtool, rrdcached,
      `script`, and, where `bench/setup.sh` and pipx succeeded, `redis-server` and snmpsim), when
      the build check runs, then it fails on no notice; the hand-off quotes what it reports.

## Read first

- Touches: `scripts/check-build.sh` (`step`, `role_test`, the steps "Tests" and "Tests of each
  role"), `scripts/test-check-build.sh` with its own cargo,
  `scripts/fixtures/check-build-log.txt` and `scripts/fixtures/check-build-roles.txt` where a case
  joins them; the notices where their form changes:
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

- The build check's self-test decides criteria 1 to 5; a run of the build check in the Dev
  Container decides criterion 6.
- The scope is the project's build check and the form of the notices; a wrong result costs one
  revert.
- It touches no file the template ships and nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) names, and fits
  under the cap of clause 6.
- A wrong result shows as a red build check on a tree whose tests all ran, or as a notice it
  missed; the revert undoes it.
- Stop: when the build check cannot see the notices without a change of `scripts/check-all.sh`,
  the session records a finding in the backlog and hands off. The finding names whether it lies
  in the template's lines of that file or in the project's. When `redis-server` or snmpsim is
  missing from the Dev Container, the session names it in the hand-off and does not install it.
