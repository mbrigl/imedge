# Two test targets of the hub and the node failed under host load on their readiness waits

**Observed.** `nuc gate` failed on 240f2f95, on the branch of pull request #77, while the host's
load average stood near 170 on 24 cores, from processes outside the Dev Container. Besides a trap
test of the SNMP adapter (ticket 04 of the revision of 2026-12-30), two targets timed out: the
enrollment tests of the hub (`crates/imedge-hub/tests/enrollment.rs`) and the scenario tests of the
node (`crates/imedge-node/tests/scenarios.rs`), on their readiness wait of 30 seconds. Each target
passed when run again, and the gate on a329d8c0 passed. The change of that branch touched neither
target. The hand-off commit of pull request #77 names the failure under *Could not confirm*, and
it names the targets, not the tests.

**Where.** `crates/imedge-hub/tests/enrollment.rs`, `crates/imedge-node/tests/scenarios.rs`, and
the readiness waits they share, under `crates/imedge-hub/tests/common/` and
`crates/imedge-node/tests/common/`. The failing tests and their output were not kept.

**What decides it.** A flaky test is a defect
([`AGENTS.md` §5](../../AGENTS.md#5-quality-bar--definition-of-done)). The convention *A test
orders by events, not by the clock* allows a guard against a hang only "set far beyond the time
the step needs". Whether 30 seconds is that far under a load of 7 per core, or whether the host was
outside what the suite must bear, is the maintainer's to decide. Before any fix, a stall injected
at the readiness step must make the test fail, as the convention asks.
