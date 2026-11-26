# A skipped poll of the health scenario delays noticing a target that answers again

**Observed.** A target that does not answer keeps its slot of `system-info` busy for the SNMP
adapter's timeout and retry, 5 s twice, which is the scenario's interval of 10 s. The scheduler
then skips the slot's next poll. When the target answers again, the poll that would have found
it reachable may be the skipped one, so the node notices it, and the hub learns it, up to one
interval late. Since ticket 36 the skip is reported once per slot falling behind, not at every
poll; the delay stays.

**Where.** `crates/imedge-app/src/collect.rs` (`run_job`, `Lag`), the defaults of
`crates/imedge-adapter-snmp` (`Settings::new`), and `scenarios/system-info.toml`. Seen in the live
run of ticket 12 (2026-11-25).

**Why it matters.** The health of a target decides whether the other scenarios poll it, so a
target back from an outage stays unpolled for up to one more interval of the health scenario.
