# Three functions of the collection take seven parameters

**Observed.** `poll_targets`, `run_scenarios_keeping`, and `run_job` each take seven parameters,
clippy's limit of `too_many_arguments`, so one more fails the lint. Most of them are the same:
the metric store, the event sink, the inventory, the stop flag, and the event state. A context
struct would carry those once. Found by the whole-branch SNMP review of 2026-11-27 (lesser 7).

**Where.** `crates/imedge-app/src/collect.rs`.
