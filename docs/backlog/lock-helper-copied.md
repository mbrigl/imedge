# The lock that ignores poisoning is written in eight places

**Observed.** A one-line helper takes a mutex's guard and ignores poisoning
(`unwrap_or_else(PoisonError::into_inner)`). It stands as a free function `lock` in three crates
and as five methods `lock` or `lock_polls` of four types, and the idiom is written inline about 50
times more. The copies agree today; a change of the policy, such as logging a poisoned lock, would
have to find each. This is cosmetic. Found by the whole-branch SNMP review of 2026-11-27
(lesser 5).

**Where.** `crates/imedge-app/src/snmp_targets.rs`, `crates/imedge-adapter-php-hub/src/link.rs`,
and `crates/imedge-adapter-rrd/src/store.rs` (free functions); `crates/imedge-app/src/targets.rs`,
`inventory.rs` (two), `discovery.rs`, and `metric_store.rs` (methods); `git grep
PoisonError::into_inner` for the rest.
