# A target that does not answer reports a busy slot at every poll of system-info

**Observed.** A target of the hub that does not answer, such as the silent target of
`php-mesh.py`, keeps its slot of `system-info` busy for the SNMP adapter's timeout and retry,
5 s twice, which is the scenario's interval of 10 s. The scheduler then skips the slot's next
poll and logs `the poll of slot <n> still runs` at warning level every 10 s, for every such
target. The health of the target is still recorded as failing.

**Where.** `crates/imedge-app/src/collect.rs` (`run_job`), the defaults of
`crates/imedge-adapter-snmp` (`Settings::new`), and `scenarios/system-info.toml`. Seen in the live
run of ticket 12 (2026-11-25).

**Why it matters.** The journal of a node with many unreachable targets fills with one line per
target and 10 s, and a skipped slot of the health scenario delays when the target is found
reachable again by up to one interval.
