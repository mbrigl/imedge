# The SNMP contexts of a target have no named bound

**Observed.** The SNMP collector asks a target in each SNMP context its `snmp_context` records
name, such as one per VRF or VDOM, and each context repeats the scenario's whole request. The
number of contexts is bounded only indirectly, by the rows a walk keeps of the table that yields
them (`ROWS_PER_COLUMN`). A device that reports thousands of contexts multiplies its own poll by
as many. CONVENTIONS asks every input from outside to name its bound. Found by the whole-branch
SNMP review of 2026-11-27 (lesser 9).

**Where.** `crates/imedge-app/src/snmp_collect.rs` (`contexts`, the loop over a target's
contexts), and the scenarios that yield `snmp_context` records under `scenarios/`.
