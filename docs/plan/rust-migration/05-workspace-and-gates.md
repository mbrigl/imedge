# Ticket: Lay down the workspace, the build script, and the gates

## What to build

A developer clones the repository and gets a node that installs, starts, reports readiness to
systemd, and stops cleanly, with every gate of the toolchain and the dependency rules running in
CI. This is the golden path of the project and closes the remaining steps of the template setup
that need code: the toolchain in the environment, the build script, and the golden path with its
structural test.

The workspace holds the domain crate, the application crate with empty port traits, the composition
root, and the node roles as Cargo features. The build script runs the commands of the toolchain
ADR and the dependency gates. Configuration is one TOML file; an import command translates the
configuration of a PHP node. Packaging produces an RPM with the service `imedge` and the socket path
of today.

## Acceptance criteria

- [ ] Given a clean checkout, when `scripts/check-all.sh` runs, then the build script passes with
      formatting, clippy, tests, and cargo-deny.
- [ ] Given a crate that links OpenSSL added on purpose, when the build script runs, then it fails;
      the crate is removed again.
- [ ] Given the release build for x86_64 and aarch64 musl, when `ldd` inspects the binary, then it
      reports no shared library, and `cargo tree -i cc` lists only `ring`.
- [ ] Given the domain crate depending on tokio on purpose, when the structural test runs, then it
      fails.
- [ ] Given the configuration of the PHP node from the baseline, when it is imported, then every
      field arrives in the TOML file, compared field by field.
- [ ] Given the RPM installed, when the service starts and stops, then systemd reports it ready and
      stopped without error.

## Read first

- Touches: `Cargo.toml`, `rust-toolchain.toml`, `deny.toml`, `crates/`, `scripts/check-build.sh`,
  `scripts/check-all.sh`, `.github/workflows/checks.yml`, `packaging/`, `README.md`,
  `docs/ARCHITECTURE.md`, `docs/CONVENTIONS.md`
- [OPS-rust-stable-cargo](../../adr/OPS-rust-stable-cargo.md),
  [ARC-hexagonal-ports-adapters](../../adr/ARC-hexagonal-ports-adapters.md),
  [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md),
  [SEC-no-system-libraries](../../adr/SEC-no-system-libraries.md).
- `TEMPLATE-SETUP.md` (while it exists), steps 5 to 7.

## Blocked by

- None (can start immediately)

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md). Stop
at a step of `TEMPLATE-SETUP.md` that needs GitHub or the human's account.
