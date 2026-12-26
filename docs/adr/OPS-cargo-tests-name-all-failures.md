# OPS-cargo-tests-name-all-failures: Rust stable with Cargo, clippy, rustfmt, and cargo-deny, whose test command names every failing test

- **Status:** 🟢 accepted
- **Date:** 2026-12-10
- **Deciders:** Project maintainer
- **Applies to:** all Rust code, Cargo.toml, Cargo.lock, rust-toolchain.toml, deny.toml, and scripts/check-build.sh
- **Role:** toolchain

## Context

The node and the hub are built in Rust ([Strategy](../SPECIFICATION.md#strategy)). Q-1 asks for
throughput, Q-2 for static builds without system libraries. The specification's constraints ask
that the release binaries build with the current stable Rust toolchain through rustup, with a
minimum supported Rust version of that release minus two. The template ships no toolchain. The
crate evaluation is in the [reference](../reference/README.md).

Without `--no-fail-fast`, cargo stops at the first test binary that fails. A red run then names
the failing tests of one binary alone. The failures of the binaries after it stay unseen until the
next run. The test command therefore carries the flag, so that one red run shows the whole extent
of a failure. The flag changes which failures a red run reports, not which tests run or what a
green run means.

## Decision

We will build with the stable Rust toolchain and Cargo and check with clippy, rustfmt, and
cargo-deny.

1. A file `rust-toolchain.toml` pins one stable Rust version and the musl targets for x86_64 and
   aarch64.
2. The pinned version follows the current stable release.
3. The minimum supported Rust version is the pinned version minus two minor releases.
4. Release binaries are built with the pinned rustup toolchain, never with the Rust of a
   distribution.
5. The build command is `cargo build --workspace --locked`.
6. The test command is `cargo test --workspace --locked --no-fail-fast`.
7. The lint commands are `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo deny check`.
8. The script `scripts/check-build.sh` runs these commands, and the table `Build, test, and lint`
   of `nuc.toml` runs that script in `nuc gate`.
9. Behaviour sensors are the tests with `Verifies:` markers.
10. Maintainability sensors are clippy's `too_many_lines` and `cognitive_complexity`, rustc's
    `dead_code`, and the template's tests-kept sensor.
11. Architecture sensors are the bans of cargo-deny and the structural test of the shape ADR.
12. Mutation testing with cargo-mutants runs weekly on a schedule, not on every push.

**Out of scope:** nothing beyond the sentence above.

## Latitude

None.

## Alternatives considered

- **Go** — fits network daemons, but SNMP, mTLS, and storage crates without C are fewer, and the
  analysis targets Rust.
- **Nightly Rust** — unstable features are not needed.
- **A fixed minimum version, moved only by an ADR** — holds crates back. The binary is static, so
  the Rust of the target distribution does not matter.
- **The Rust of RHEL and its rebuilds** — lags behind; sqlx 0.9 needs Rust 1.94.
- **The test command `cargo test --workspace --locked`, without `--no-fail-fast`**,
  an earlier decision — a red run then names the failures of one test binary alone. The
  script came to run the flag while the record named the command without it.
- **Read a flag of reporting as no change of the command** — needs no change of the record. The
  record then says one command while the script runs another, under a *Latitude* of "None".
- **Give clause 6 a latitude for flags of reporting** — it covers later flags too. Nobody could
  then say which flags change what a run tests, and the record would no longer fix the command.

## Sources / Prior art

- [Toolchain catalogue entry](../../.agents/skills/propose-adr/concepts/toolchain.md)
- [cargo-deny](https://github.com/EmbarkStudios/cargo-deny),
  [cargo-mutants](https://github.com/sourcefrog/cargo-mutants)
- [The `cargo test` command](https://doc.rust-lang.org/cargo/commands/cargo-test.html), on
  `--no-fail-fast`: run all tests regardless of failure.

## Consequences

- Positive:
  - One command set for humans, agents, and CI.
  - A red run names every failing test, so one run shows the whole extent of a failure.
- Negative / trade-offs:
  - A build host needs rustup; distribution packages of Rust cannot build the node.
  - A red run takes longer, since it runs every test binary to its end.

## Enforcement

The golden path's tests cite this ADR with a `Verifies:` marker:

- `crates/imedge-node/tests/service.rs` and `crates/imedge-hub/tests/service.rs`;
- `crates/imedge-node/tests/architecture.rs`, the structural test of clause 11;
- `scripts/test-check-build.sh`, the self-test of the build check;
- `scripts/test-sensor-mutants.sh`, the self-test of the mutation sensor of clause 12.

The rule `github/check-lists` of nuc holds the build job to `nuc gate --ci` and to the required
checks, so that CI runs the table `Build, test, and lint` as `nuc gate` does locally.

The self-test of the build check fails when the step Tests stops at the first failing test
binary. Its table `scripts/fixtures/check-build-log.txt` holds a case with two failing test
binaries, and both must be named.

Clause 12 is enforced by `.github/workflows/mutants.yml`. Its weekly schedule runs cargo-mutants
on the functions that the past week's commits changed, through `scripts/sensor-mutants.sh`. A run
started by hand with the scope full mutates the whole workspace.
