# The clock in milliseconds is copied into three crates

**Observed.** `now_ms`, the milliseconds since the Unix epoch, is written out identically in the
discovery of the application crate, the discovery of the SNMP adapter, and the state store, and
twice more in tests. The migration's own copy went with branch fix C. Each copy decides on its own
what a clock before 1970 gives. Found by the whole-branch SNMP and store reviews of 2026-11-27
(SNMP lesser 5, store lesser 5).

**Where.** `crates/imedge-app/src/discovery.rs`, `crates/imedge-adapter-snmp/src/discovery.rs`,
`crates/imedge-adapter-store/src/lib.rs`, `crates/imedge-adapter-store/tests/store.rs`, and
`crates/imedge-node/tests/migrate_php.rs`.
