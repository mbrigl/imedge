# Ticket: The build script reports the seconds of each step

## What to build

The step "Build, test, and lint" of `scripts/check-all.sh` took 401 s of about 470 s in ticket 34,
448 s and 478 s in ticket 37, and 959 s under load in ticket 36. `scripts/check-build.sh` runs
build, tests, clippy, the dependency gates, the tests of `imedge-node` with the `edge` and the
`hub` feature alone, the `bench` feature, and two musl release builds, and prints no time per
step. The design revision cannot tell which step costs what, nor whether a slow one found
anything. Each step's seconds become part of its output, as `check-all.sh` prints its checks'.

## Acceptance criteria

- [ ] Given a run of `scripts/check-build.sh`, when each step ends, then a line names the step and
      its seconds.
- [ ] Given the self-test of the build script, when it runs, then a case holds the line's form.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes.

## Read first

- Touches: `scripts/check-build.sh`, `scripts/test-check-build.sh`, `scripts/fixtures/`
- NUC-checks-are-bash, *Decision*; `docs/CONVENTIONS.md`: "A check's cases are a table".

## Blocked by

- None (can start immediately)

## Mode

unattended: the self-test decides it; output only, undone by one revert. A step whose outcome
changes is a wrong result. Stop and hand off when the timing needs a tool outside bash and
coreutils.
