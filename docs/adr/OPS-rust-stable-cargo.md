# OPS-rust-stable-cargo: Rust stable with Cargo, clippy, rustfmt, and cargo-deny

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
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
2. The build command is `cargo build --workspace --locked`.
3. The test command is `cargo test --workspace --locked`.
4. The lint commands are `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo deny check`.
5. The script `scripts/check-build.sh` runs these commands, and `scripts/check-all.sh` runs that
   script.
6. Behaviour sensors are the tests with `Verifies:` markers.
7. Maintainability sensors are clippy's `too_many_lines` and `cognitive_complexity`, rustc's
   `dead_code`, and the template's tests-kept sensor.
8. Architecture sensors are the bans of cargo-deny and the structural test of the shape ADR.
9. Mutation testing with cargo-mutants runs weekly on a schedule, not on every push.

**Out of scope:** the minimum supported Rust version, which the toolchain file pins and a later
change moves.

## Latitude

None.

## Alternatives considered

- **Go** — fits network daemons, but SNMP, mTLS, and storage crates without C are fewer, and the
  analysis targets Rust.
- **Nightly Rust** — unstable features are not needed.

## Sources / Prior art

- [Toolchain catalogue entry](../../.agents/skills/propose-adr/concepts/toolchain.md)
- [cargo-deny](https://github.com/EmbarkStudios/cargo-deny),
  [cargo-mutants](https://github.com/sourcefrog/cargo-mutants)

## Consequences

- Positive: one command set for humans, agents, and CI.
- Negative / trade-offs: sqlx 0.9 needs Rust 1.94; distribution packages lag behind.
- Follow-ups: the job of `checks.yml` that sets up Rust and runs the build script.

## Enforcement

The golden path's tests cite this ADR with a `Verifies:` marker. The rule `docs/check-lists` of
`scripts/check-docs.sh` holds the build job, the local runner, and the required checks together.
