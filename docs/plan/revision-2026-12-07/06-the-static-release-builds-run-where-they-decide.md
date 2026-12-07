# Ticket: The static release builds run where they decide something

## What to build

The step *Static release binaries* of `scripts/check-build.sh` builds `imedge`, `imedge-hub`, and
`imedge-shadow-compare` for x86_64 and aarch64 with musl on every run of `scripts/check-all.sh`.
It took 723 s of the about 1,700 s of the step *Build, test, and lint* at ticket 21 of the hub. No
logged red run of the hub plan, 14 in all, failed in it. The steps *Only ring and libsqlite3-sys
compile C code*, *SQLite bundled, without extensions*, and *The hub without its feature mysql holds
no MySQL client* already decide most of Q-2 from the dependency graph in seconds.

Q-2 asks that the release binaries build statically. The README's section *Build, Test & Run*
lists the release build, and
[`AGENTS.md` §5](../../../AGENTS.md#5-quality-bar--definition-of-done) has
`scripts/check-all.sh` run the commands of that section. So whether the local run keeps the
build is the maintainer's choice. Options:

- the local run builds one target, x86_64, and CI builds both;
- the local run builds the release binaries only when `Cargo.toml`, `Cargo.lock`, a build script,
  or `.cargo/` changed, and CI always;
- the step stays as it is, and this ticket closes with the reason.

The session lays the options before the maintainer with the times of each, and builds the chosen
one.

## Acceptance criteria

- [ ] Given the maintainer's choice, when `scripts/check-all.sh` runs on a change that touches no
      dependency, then the step does what the choice says, and the run names what it skipped.
- [ ] Given a change to `Cargo.lock`, when CI runs, then both targets build statically; the local
      run does what the choice says.
- [ ] Given the README's section *Build, Test & Run*, when it is read after the change, then it
      says where each release build runs.

## Read first

- Touches: `scripts/check-build.sh`, `scripts/test-check-build.sh`, `.github/workflows/checks.yml`,
  `README.md` (*Build, Test & Run*)
- `docs/SPECIFICATION.md`: Q-2.
- [SEC-no-system-libraries](../../adr/SEC-no-system-libraries.md) and
  [OPS-devcontainer-carries-arm64-musl-headers](../../adr/OPS-devcontainer-carries-arm64-musl-headers.md):
  header, *Decision*, *Enforcement*.

## Blocked by

- None (can start immediately)

## Mode

with the human: the choice moves what the local gate decides for Q-2, and it touches the workflow
of CI.
