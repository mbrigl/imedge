# Ten public functions under crates/*/src/ serve only tests

**Observed.** `scripts/sensor-test-hooks.sh`, run on the tree where ticket 04 of the revision of
2026-12-10 began, listed 14 public functions that no production path names. The hand-off of that
ticket judged ten of them hooks for tests in the public API, against the convention *A hook for
tests stays out of the public API*. Four of them read a state, two check a text as the build does,
and four set or clear a state. Each would move behind a feature `testing` of its crate, or into its
tests, as ticket 11 of the design revision of 2026-11-28 moved `RedbStateStore::keeping`.

The other four are no hooks for tests. `TransitionMode::is_on` and `Registry::by_path` are named
by nothing at all; `Binding::shares` is a plain predicate of a public enum, beside
`bound_to_a_tenant`; and `docs/ARCHITECTURE.md` names `record_metric_file` as the entry of the
import of a PHP hub.

**Where.**

- `crates/imedge-adapter-icinga/src/api.rs` and `src/spool.rs`: `with_log`, a sink of the log
  lines (`tests/stream.rs`, `tests/spool.rs`).
- `crates/imedge-adapter-rrd/src/store.rs`: `rrdcached_pid` (`tests/store.rs`).
- `crates/imedge-adapter-snmp/src/lib.rs`: `cached_clients` and `built_clients`
  (`tests/agent.rs`).
- `crates/imedge-adapter-sqlite/src/lib.rs`: `credential_key` (`tests/credentials.rs`).
- `crates/imedge-app/src/management.rs`: `ChangeStream::identifying`; production builds the
  stream with `identified_by`.
- `crates/imedge-app/src/targets.rs`: `reset_variants`, named only by its own unit test. Its
  doc comment reads as an operation, but no document names a caller for it, as
  `docs/ARCHITECTURE.md` names the import of a PHP hub for `record_metric_file`. It moves, or an
  operation of the node calls it.
- `crates/imedge-domain/src/profile.rs` and `src/scenario.rs`: `check_profile` and
  `check_definition` (`tests/profiles.rs`, `tests/definitions.rs`); `build.rs` parses the files
  itself.
