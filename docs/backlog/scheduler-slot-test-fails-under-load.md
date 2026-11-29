# The test of the scheduler's slots failed once under load

**Observed.** On 2026-11-29 a run of `scripts/check-all.sh` on `feat/mesh-hardening`, at
f0c4477, failed `an_snmp_scenario_polls_each_target_in_its_slot_of_the_php_scheduler`
(`crates/imedge-app/src/collect.rs`): a poll of `192.0.2.13:161`, whose slot is 3, started late, in
slot 4. The run changed nothing of `imedge-app`. The test runs the scheduler for 1 s in real time,
with an interval of 400 ms in 20 slots of 20 ms, and asserts that each poll starts within its
slot. During the run, a second `scripts/check-all.sh` of another session started on the same
machine, with a load average of 38 on 16 processors right after. The test passed alone right
after, in 1.0 s. Since the test failed, `cargo test` stopped there, and the tests of the crates
after it did not run in that run.

A flaky test is a defect
([`AGENTS.md` §5](../../AGENTS.md#5-quality-bar--definition-of-done)), so nobody re-ran the checks
until they were green.

**Where.** `crates/imedge-app/src/collect.rs` (the test, `run_scenarios`, and `Spread::slot_at`).

**Options for the maintainer.**

- Have the test take the slot a poll was due in from the scheduler, not from the wall clock when
  the poll started, so a late thread does not fail it.
- Give the slots of the test a length that holds under the load of two runs of the checks.
