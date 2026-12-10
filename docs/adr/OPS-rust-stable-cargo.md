# OPS-rust-stable-cargo: Rust stable with Cargo, clippy, rustfmt, and cargo-deny

- **Status:** ⚪ superseded by [OPS-cargo-tests-name-all-failures](OPS-cargo-tests-name-all-failures.md)
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** all Rust code, Cargo.toml, Cargo.lock, rust-toolchain.toml, deny.toml, and scripts/check-build.sh
- **Role:** toolchain

## Context

The node is rebuilt in Rust ([Strategy](../SPECIFICATION.md#strategy)). Q-1 asks for throughput,
Q-2 for static builds without system libraries. The template ships no toolchain. The crate
evaluation is in the [reference](../reference/README.md).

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
6. The test command is `cargo test --workspace --locked`.
7. The lint commands are `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo deny check`.
8. The script `scripts/check-build.sh` runs these commands, and `scripts/check-all.sh` runs that
   script.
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
- **A fixed minimum version, moved only by an ADR** — holds crates back; the binary is static, so
  the Rust of the target distribution does not matter.
- **The Rust of RHEL and its rebuilds** — lags behind; sqlx 0.9 needs Rust 1.94.

## Sources / Prior art

- [Toolchain catalogue entry](../../.agents/skills/propose-adr/concepts/toolchain.md)
- [cargo-deny](https://github.com/EmbarkStudios/cargo-deny),
  [cargo-mutants](https://github.com/sourcefrog/cargo-mutants)

## Consequences

- Positive: one command set for humans, agents, and CI.
- Negative / trade-offs: a build host needs rustup; distribution packages of Rust cannot build
  the node.
- Follow-ups: the job of `checks.yml` that sets up Rust and runs the build script.

## Enforcement

The golden path's tests cite this ADR with a `Verifies:` marker. The rule `docs/check-lists` of
`scripts/check-docs.sh` holds the build job, the local runner, and the required checks together.

**Not yet enforced:** clause 12. No workflow runs cargo-mutants yet. A follow-up adds the weekly
schedule.
