# The checks of a push were red once, and the output that would name the cause was cut off

**Observed.** On 2026-11-30 the pre-push hook refused a push of `fix/scheduler-slot-test` at
75d40b9: `scripts/check-all.sh --changed` reported "FAILED: Build, test, and lint". The session
that pushed kept only the last four lines of the hook's output, so the failing step and test are
unknown. The same command passed right after, and so did a full `scripts/check-all.sh` on that
commit before. A search of about one hour on 2026-12-01 did not reproduce the failure: 8 runs of
the hook's command, 5 runs of `cargo test --workspace` under 64 busy loops, over 1,500 runs of
single test binaries under load, and 96 concurrent runs of `cargo deny check` all passed. The
logs lie in `.scratch/flaky-hunt/` of that machine, which git ignores.

Suspects, none confirmed:

- the scenario test that binds a freed port (`docs/backlog/scenario-test-rebinds-a-freed-port.md`);
- a test with a fixed limit on elapsed time, such as `took < 800ms` in
  `crates/imedge-adapter-php-hub/tests/links.rs` or the simulator test of
  `docs/backlog/simulator-privacy-cases-time-out-once.md`;
- a network error of `cargo deny check`, which reads the advisory database and, for
  `yanked = "deny"`, the crates.io index.

**Where.** `scripts/check-build.sh` (its "Tests" steps stop at the first failing test binary;
`--no-fail-fast` would show every failing test of a run). A session must keep the whole output of
the checks of a push, so that the next failure names its cause.
