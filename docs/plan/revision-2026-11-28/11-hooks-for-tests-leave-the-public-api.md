# Ticket: Hooks for tests leave the public API

## What to build

`RedbStateStore::keeping` (`crates/imedge-adapter-store/src/lib.rs`) sets how many stream entries
the store keeps, and `MetricQueue::measurements` (`crates/imedge-app/src/metric_store.rs`) copies
what a queue holds. Only tests call them, in other crates too, so `#[cfg(test)]` cannot hide them,
and production code may call them. The whole-branch store review of 2026-11-27 found it (lesser 6).
The mesh-hardening reviews met the same pressure: ticket 05 tested a log line by reading the source,
to keep a log hook out of the public API.

Such hooks stand behind a Cargo feature for tests or in a test-support module that only
dev-dependencies enable, as `imedge-adapter-pki` does with its feature `testing`. A build without
the feature offers neither. Behaviour stays.

## Acceptance criteria

- [ ] Given a probe call of `keeping` and of `measurements` added to the production code of a crate
      that depends on each, when `cargo check --workspace --locked` runs without `--all-targets`,
      then it fails, and the hand-off names the probe and its output; a structural test that holds
      the same may replace the experiment.
- [ ] Given the tests that call them today, when they run, then each passes unchanged.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes, its runs with single
      features included, and no test is weakened.

## Read first

- Touches: `crates/imedge-adapter-store/src/lib.rs`, `crates/imedge-adapter-store/Cargo.toml`,
  `crates/imedge-app/src/metric_store.rs`, `crates/imedge-app/Cargo.toml`,
  `crates/imedge-adapter-store/tests/store.rs`, `crates/imedge-app/src/collect.rs`,
  `crates/imedge-node/tests/rrd_files.rs`, `crates/imedge-adapter-icmp/tests/icmp.rs`,
  `crates/imedge-adapter-tcp/tests/php_parity.rs`, `Cargo.toml`
- `crates/imedge-adapter-pki/Cargo.toml` and `crates/imedge-adapter-pki/src/testing.rs`: the pattern
  to copy.
- OPS-rust-stable-cargo, *Decision* and *Enforcement*; `docs/CONVENTIONS.md`: "Pure utility crates".

## Blocked by

- docs/plan/revision-2026-11-28/04-the-collection-takes-its-shared-parts-as-one-context.md

## Mode

unattended: the build and the suite decide it, and one revert undoes it; it touches no peer link or
credential. A hook left public shows in the build of the first criterion. Stop and hand off when a
hook has a caller outside tests after all.
