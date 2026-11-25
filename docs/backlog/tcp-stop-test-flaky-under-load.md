# The TCP adapter's stop test fails under load

**Observed.** `a_stop_ends_a_saturated_poll_after_the_checks_in_flight` of
`crates/imedge-adapter-tcp/src/lib.rs` failed once in a run of `scripts/check-all.sh` at load
average 9 (the re-review of ticket 31, 2026-11-25), and passed in the runs before and after. It
stops a poll after a sleep of 200 ms and asserts on wall-clock time (under 2 s) and on exactly two
checks in flight. Under load the poll may have started fewer or more checks by the time the stop
comes, or the checks of about 1 s each may take longer, so the test decides on the scheduler, not
on the collector. A flaky test is a defect
([`AGENTS.md` §5](../../AGENTS.md#5-quality-bar--definition-of-done)): it needs a stop that the
test orders against the checks, such as a check that signals when it starts.

**Where.** `crates/imedge-adapter-tcp/src/lib.rs`, the test above and `TcpCollector::stop`.
