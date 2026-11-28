# Hooks for tests sit in the public API

**Observed.** `RedbStateStore::keeping` sets how many stream entries the store keeps, and
`MetricQueue::measurements` copies what a queue holds. Only tests call them, in other crates too,
so `#[cfg(test)]` cannot hide them, and production code could call them. A feature for tests, or
a test-support module, would keep them out of the API. Found by the whole-branch store review of
2026-11-27 (lesser 6).

**Where.** `crates/imedge-adapter-store/src/lib.rs` (`keeping`) and
`crates/imedge-app/src/metric_store.rs` (`measurements`).
