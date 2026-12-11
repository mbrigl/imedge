# Ticket: The hooks for tests leave the public API

## What to build

`scripts/sensor-test-hooks.sh` lists 14 public functions under `crates/*/src/` that no production
path names. The hand-off of ticket 04 of the revision of 2026-12-10 judged ten of them hooks for
tests in the public API, against the convention *A hook for tests stays out of the public API*.
This ticket takes up the backlog entry `public-functions-held-for-tests-alone`, which the commit
that filed it deleted.

By the maintainer's decision of 2026-12-11:

- These nine hooks move behind a feature `testing` of their crate, or into its tests, as ticket
  11 of the design revision of 2026-11-28 moved `RedbStateStore::keeping`:
  - `with_log` of `crates/imedge-adapter-icinga/src/api.rs` and of `src/spool.rs`;
  - `rrdcached_pid` of `crates/imedge-adapter-rrd/src/store.rs`;
  - `cached_clients` and `built_clients` of `crates/imedge-adapter-snmp/src/lib.rs`;
  - `credential_key` of `crates/imedge-adapter-sqlite/src/lib.rs`;
  - `ChangeStream::identifying` of `crates/imedge-app/src/management.rs`;
  - `check_profile` of `crates/imedge-domain/src/profile.rs` and `check_definition` of
    `crates/imedge-domain/src/scenario.rs`.
- These three are deleted, with the unit test that alone names `reset_variants`:
  - `reset_variants` of `crates/imedge-app/src/targets.rs`;
  - `TransitionMode::is_on` of `crates/imedge-adapter-php-hub/src/trust.rs`;
  - `Registry::by_path` of `crates/imedge-adapter-rest/src/description.rs`.
- `Binding::shares` of `crates/imedge-adapter-rest/src/description.rs` and `record_metric_file`
  of `crates/imedge-adapter-sqlite/src/lib.rs` stay.

Each crate whose tests call a moved hook turns the feature on in its dev-dependencies. A crate
that gains the feature declares it as `crates/imedge-adapter-pki` does.

## Acceptance criteria

- [ ] Given the tree, when `scripts/sensor-test-hooks.sh` runs, then it lists `Binding::shares`
      and `record_metric_file` and no other function.
- [ ] Given the build of each role without the feature `testing`, when the build check's steps
      "Build", "Composition crates apart", and "Tests of each role" run, then they pass: the roles
      still build without the hooks.
- [ ] Given the tests that called the hooks, when they run, then they pass unchanged in what they
      assert; `cargo test -p imedge-adapter-php-hub` among them, whose unit tests in `src/stream.rs`
      call `ChangeStream::identifying`.

## Read first

- Touches: the source files named above; `Cargo.toml` of `imedge-adapter-icinga`,
  `imedge-adapter-rrd`, `imedge-adapter-snmp`, `imedge-adapter-sqlite`, `imedge-app`,
  `imedge-domain`, `imedge-node`, `imedge-hub`, and `imedge-adapter-php-hub` (its
  dev-dependency on `imedge-app` with `testing`); the tests that call the hooks:
  `crates/imedge-adapter-icinga/tests/stream.rs`, `crates/imedge-adapter-icinga/tests/spool.rs`,
  `crates/imedge-adapter-rrd/tests/store.rs`, `crates/imedge-adapter-snmp/tests/agent.rs`,
  `crates/imedge-adapter-sqlite/tests/credentials.rs`, `crates/imedge-hub/tests/credentials.rs`,
  `crates/imedge-domain/tests/profiles.rs`, `crates/imedge-domain/tests/definitions.rs`, and the
  tests of `crates/imedge-node/tests/` that call `identifying` (`golden_stream.rs`,
  `compat_over_links.rs`, `shadow_streams.rs`, `rrd_files.rs`, `switched_rows.rs`,
  `follow_and_accept.rs`), the unit tests of `crates/imedge-adapter-php-hub/src/stream.rs` (from
  line 335), and the unit tests of `crates/imedge-app/src/calls.rs`, which need only the hook's
  `cfg(any(test, feature = "testing"))`.
- [ARC-hexagonal-ports-adapters](../../adr/ARC-hexagonal-ports-adapters.md),
  [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md),
  [SEC-hub-credential-key-in-file](../../adr/SEC-hub-credential-key-in-file.md) (the credential
  key).
- `docs/CONVENTIONS.md`: *A hook for tests stays out of the public API*.
- The golden path: `TestCa` behind the feature `testing` of `crates/imedge-adapter-pki`.
- The seam: the test hooks sensor and the crates' own tests.
- Order: after ticket 01, both change the tests of `imedge-node`; after ticket 02, both change
  the tests of `imedge-hub`; after ticket 06, the notices of
  `crates/imedge-adapter-rrd/tests/store.rs`.

## Blocked by

- docs/plan/backlog-defects-hygiene/01-the-renewal-test-holds-under-load.md
- docs/plan/backlog-defects-hygiene/02-the-database-poll-test-holds-under-load.md
- docs/plan/backlog-defects-hygiene/06-the-full-check-sees-tests-that-check-nothing.md

## Mode

unattended:

- The test hooks sensor, the build check's gates, and the crates' tests decide the criteria.
- The scope is visibility and features; no production path changes. A wrong result costs one
  revert.
- It touches the hub's credential key, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification (clause 9), Q-4
  first. It fits under the cap of clause 6.
- A wrong result shows as a red build of a role or a hook still listed by the sensor; the revert
  undoes it.
- Stop: when a hook turns out to have a production caller the sensor missed, the session keeps
  it public, names it in the hand-off, and goes on with the rest.
