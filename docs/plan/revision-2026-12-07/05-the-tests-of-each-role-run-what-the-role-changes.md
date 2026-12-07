# Ticket: The tests of each role run what the role changes, not the whole suite again

## What to build

`scripts/check-all.sh` took 568 s at ticket 01 of the hub and about 1,900 s at ticket 27. The step
*Build, test, and lint* of `scripts/check-build.sh` is the slowest and decides the length of the
run. Its own times in the second run of ticket 21:

- *Tests*, `cargo test --workspace`: 410 s;
- *Tests of each role* (`role_tests`): 558 s;
- *Static release binaries*: 723 s.

`role_tests` runs the edge's whole suite again with `--no-default-features` and with
`--features bench`, and the hub's whole suite with `--features mysql`. It also runs both suites
alone with their default features, `cargo test -p imedge-node` and `cargo test -p imedge-hub`. Each
crate then builds with the features of its own build rather than those the workspace unifies, as the
comment of `role_tests` says. So `tests/follow_and_accept.rs` (31 s) and `tests/scenarios.rs` (22 s)
each run three times more, four times in all. In the hub plan the step caught one stale test, at
ticket 14: a test of the build without the PHP hub's feature still expected the old behaviour.

The ticket runs, under a feature set other than the default, only the tests whose build or result
depends on it. That set comes from the code: a test target or module gated by `cfg(feature = ...)`,
or one that the hand-off names with its reason. A set read only from `cfg(feature = ...)` misses a
test whose build differs by the unification of features alone, which is the purpose of the two runs
with default features; the session keeps such tests in the step. The edge's build without default
features keeps its clippy run. The suite keeps every test: what leaves `role_tests` still runs in
*Tests*.

## Acceptance criteria

- [ ] Given `scripts/check-build.sh`, when it runs, then *Tests of each role* runs each test that
      the feature set compiles differently or that the hand-off names, and no other test twice.
- [ ] Given the stale test of ticket 14 put back as a case, when the step runs, then it fails.
- [ ] Given a test whose build differs only by the features the workspace unifies, when the step
      runs, then it still runs in *Tests of each role*.
- [ ] Given a run of `scripts/check-all.sh` before and after the change on one machine, when their
      times are read, then the hand-off names both, and *Tests of each role* takes less.
- [ ] Given `scripts/test-check-build.sh`, when it runs, then its cases pass, and a case holds a
      feature-gated test to the step.

## Read first

- Touches: `scripts/check-build.sh`, `scripts/test-check-build.sh`, `scripts/fixtures/` (its
  table), `crates/imedge-node/Cargo.toml`, `crates/imedge-hub/Cargo.toml` (read)
- [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md) *Enforcement*, and
  [DAT-hub-optionally-on-php-mysql](../../adr/DAT-hub-optionally-on-php-mysql.md) *Consequences*:
  the build script builds and tests the hub with and without the feature.
- `docs/CONVENTIONS.md`: "A check's cases are a table".

## Blocked by

- None (can start immediately)

## Mode

with the human: which tests depend on a feature is a judgement that removes runs from the gate,
and [`AGENTS.md` §5](../../../AGENTS.md#5-quality-bar--definition-of-done) forbids weakening the
suite. The maintainer confirms the list the session derives before the step narrows.
