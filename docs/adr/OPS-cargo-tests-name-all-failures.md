# OPS-cargo-tests-name-all-failures: Rust stable with Cargo, clippy, rustfmt, and cargo-deny, whose test command names every failing test

- **Status:** 🟢 accepted
- **Date:** 2026-12-10
- **Deciders:** Project maintainer
- **Applies to:** all Rust code, Cargo.toml, Cargo.lock, rust-toolchain.toml, deny.toml, and scripts/check-build.sh
- **Supersedes:** [OPS-rust-stable-cargo](OPS-rust-stable-cargo.md)
- **Role:** toolchain

## Context

[OPS-rust-stable-cargo §6](OPS-rust-stable-cargo.md) fixes the test command as
`cargo test --workspace --locked`, and its *Latitude* is "None". Without `--no-fail-fast`, cargo
stops at the first test binary that fails. A red run then names the failing tests of one binary
alone, and the failures of the binaries after it stay unseen until the next run.

Ticket 09 of the plan `takeover-hardening` asked that a red build check name every failing test.
Its commit runs the step Tests of `scripts/check-build.sh` as
`cargo test --workspace --locked --no-fail-fast`, and the `cargo test` runs of the step Tests of
each role with the same flag. The review of that branch found that the step no longer runs the
command that clause 6 fixes. On 2026-12-10 the maintainer decided to supersede the ADR rather than
read the flag as no change of the command.

An accepted ADR is not edited, and the record supersedes a whole ADR, not one clause. This ADR
therefore restates OPS-rust-stable-cargo with its clause numbers. It changes these parts:

- clause 6, the test command, which gains `--no-fail-fast`;
- the *Enforcement*, whose note on clause 12 is stale. `.github/workflows/mutants.yml` has run
  cargo-mutants on a weekly schedule since 4c4a6d6a.

It leaves every other clause, the *Latitude*, and the *Out of scope* as they stand. The context,
the alternatives, and the sources of the old ADR keep their weight and are repeated here
unchanged.

The node is rebuilt in Rust ([Strategy](../SPECIFICATION.md#strategy)). Q-1 asks for throughput,
Q-2 for static builds without system libraries. The template ships no toolchain. The crate
evaluation is in the [reference](../reference/README.md).

The other questions of the `propose-adr` skill were not put to the maintainer. The flag changes
which failures a red run reports, not which tests run or what a green run means.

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
- **Keep OPS-rust-stable-cargo, and read a flag of reporting as no change of the command** (the
  review's first option). It needs no new ADR. The record then says one command while the script
  runs another, under a *Latitude* of "None". The maintainer chose the supersession.
- **Drop `--no-fail-fast` from the script again.** The record and the script agree without an
  ADR. A red run then names the failures of one test binary alone, which ticket 09 exists to end.
- **Give clause 6 a latitude for flags of reporting.** It covers later flags too. Nobody could
  then say which flags change what a run tests, and the record would no longer fix the command.

## Sources / Prior art

- [OPS-rust-stable-cargo](OPS-rust-stable-cargo.md), which this ADR restates.
- [Toolchain catalogue entry](../../.agents/skills/propose-adr/concepts/toolchain.md)
- [cargo-deny](https://github.com/EmbarkStudios/cargo-deny),
  [cargo-mutants](https://github.com/sourcefrog/cargo-mutants)
- [The `cargo test` command](https://doc.rust-lang.org/cargo/commands/cargo-test.html), on
  `--no-fail-fast`: run all tests regardless of failure.
- The commit of ticket 09 of `takeover-hardening`, which adds the flag to
  `scripts/check-build.sh`, and the review of that branch, which found the conflict with clause 6.
- 4c4a6d6a, which adds `.github/workflows/mutants.yml` and `scripts/sensor-mutants.sh`.

## Consequences

- Positive:
  - One command set for humans, agents, and CI.
  - A red run names every failing test, so one run shows the whole extent of a failure.
  - The record says the command the script runs.
- Negative / trade-offs:
  - A build host needs rustup; distribution packages of Rust cannot build the node.
  - A red run takes longer than before, since it runs every test binary to its end.
  - The restatement repeats eleven clauses that do not change.
  - The flip moves 5 `Verifies:` markers in 5 files from the old ADR to this one, since
    `scripts/check-traceability.sh` fails a marker that cites a superseded ADR. Every clause keeps
    its number, so a cited clause moves with its identifier alone.
- Follow-ups:
  - The flip of the status lines moves the citations of OPS-rust-stable-cargo in the same change:
    the markers, the comments of the scripts, workflows, and configuration files, the overview,
    the README, and `CONTRIBUTING.md`.
  - The README's *Build, Test & Run* and the header of `scripts/check-build.sh` name the test
    command with `--no-fail-fast`.

## Enforcement

The golden path's tests cite this ADR with a `Verifies:` marker. The rule `docs/check-lists` of
`scripts/check-docs.sh` holds the build job, the local runner, and the required checks together.

The self-test of the build check, `scripts/test-check-build.sh`, fails when the step Tests stops
at the first failing test binary. Its table `scripts/fixtures/check-build-log.txt` holds a case
with two failing test binaries, and both must be named.

Clause 12 is enforced by `.github/workflows/mutants.yml` since 4c4a6d6a. Its weekly schedule runs
cargo-mutants on the functions that the past week's commits changed, through
`scripts/sensor-mutants.sh`, by the maintainer's decision 67 of 2026-12-07. A run started by hand
with the scope full mutates the whole workspace.
