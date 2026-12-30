# Ticket: the copy of async-snmp removed

## What to build

The workspace builds on async-snmp 0.20.2 alone. The copy under `vendor/`, its patch entry, and
the second dependency name of the earlier tickets, in `proto-snmp` and in the dev-dependencies of
the SNMP adapter, are gone. The tests that built messages or
agents with the copy build them with the release: the padding tests, and the stand-in agents of
the SNMP adapter. A workspace outside this repository builds the protocol crates by the one
dependency entry the README states, and the outside consumer check proves it in `nuc gate`. The
notices, the build files, and the architecture overview no longer name the copy.

## Acceptance criteria

- [ ] Given the workspace, when it builds, then the lock file names async-snmp 0.20.2 or later
      from crates.io once, `vendor/` does not exist, and `Cargo.toml` has no `[patch.crates-io]`
      entry and no `exclude` of `vendor/`.
- [ ] Given the new architecture test, when Cargo.lock names another source than crates.io for
      async-snmp, or a version below 0.20.2, or `Cargo.toml` patches async-snmp, or `vendor/`
      exists, then the test fails and names the cause.
- [ ] Given the padding test of `proto-snmp`, when it runs with `cargo test -p proto-snmp` in a
      workspace outside this repository, then it passes and needs no dev-dependency.
- [ ] Given the padding test of `proto-snmp`, when the decoding of SNMPv3 answers rejects a whole
      block of DES padding, then the test fails.
- [ ] Given the stand-in agents of the SNMP adapter's tests on the release, when every test of the
      adapter runs, then each passes as on the base.
- [ ] Given `scripts/check-outside-consumer.sh`, when it runs offline after the workspace's
      build, then it builds the protocol crates by the README's entry without a patch entry, and
      runs the padding test there. A `[[check]]` table of `nuc.toml` declares it, its self-test
      passes, and the comment of `nuc.toml` on the scripts run on instruction no longer names it.
- [ ] Given the notices of `proto-snmp` and `THIRD-PARTY-NOTICES.md`, when they are read, then
      they name async-snmp 0.20.2 from crates.io with its licences, and no copy.
- [ ] Given `docs/ARCHITECTURE.md`, `CONTRIBUTING.md`, the root `README.md`, the comments of the
      build files, and the README of `proto-snmp`, when they are read, then none states the copy or
      the patch entry as the way the workspace builds.
- [ ] Given the tests and the script that the Enforcement of OPS-async-snmp-from-its-release
      names, when `nuc check` runs, then each cites OPS-async-snmp-from-its-release with
      `Verifies:`, and none cites OPS-async-snmp-vendored-and-patched.
- [ ] Given the change, when `nuc gate` runs, then it passes.

## Read first

- Touches: `vendor/`, `Cargo.toml`, `Cargo.lock`, `deny.toml`, `.gitattributes`, `nuc.toml`,
  `README.md`, `CONTRIBUTING.md`, `THIRD-PARTY-NOTICES.md`, `docs/ARCHITECTURE.md`,
  `.github/workflows/checks.yml`, `crates/proto-snmp/Cargo.toml`, `crates/proto-snmp/README.md`,
  `crates/proto-snmp/NOTICE.md`, `crates/proto-snmp/src/`, `crates/proto-snmp/tests/des_padding.rs`,
  `crates/imedge-adapter-snmp/Cargo.toml`, `crates/imedge-adapter-snmp/tests/`,
  `crates/imedge-adapter-systemd/src/activation.rs`, `crates/imedge-node/tests/architecture.rs`,
  `scripts/check-outside-consumer.sh`, `scripts/test-check-outside-consumer.sh`,
  `scripts/test-check-build.sh`
- The proposed ADR OPS-async-snmp-from-its-release, clauses 1, 2, 3, 8, 9, and 10, and its
  Enforcement; it binds this work.
- OPS-uncached-crate-check-on-instruction §4: the end of the exception of the outside consumer
  check, which this ticket meets.
- OPS-protocol-crates-here-under-mit §3, §6, §7, §8, §9: the publication bar and the notices
  of the protocol crates.
- The golden path: the architecture tests of the protocol crates, for the new test of clauses 1
  and 2.
- The seam: the architecture tests of the node, the padding tests, the adapter's tests, and the
  outside consumer check with its self-test.

## Blocked by

- docs/plan/async-snmp-from-its-release/02-traps-on-the-release.md

## Mode

unattended

Review: shared. The ticket touches no peer link, certificate, credential, tenant isolation,
compatibility contract, or data migration (OPS-claude-code-splits-reviews §8). Its test agents hold
stand-in credentials only.

- **A test decides it:** every criterion is a test of the workspace or a check of `nuc gate`; the
  text criteria are read by the review.
- **Isolated:** the change removes the copy and rewrites tests and documents. A wrong result costs
  one revert of the ticket's commits, which brings the copy back.
- **The harness:** it touches nothing the maintainer keeps, and it is one ticket of the cap.
- **Noticed and undone:** a failing test or check shows a wrong result; the revert undoes it. The
  passing tests, the outside consumer check, and `nuc gate` prove it right.
- **The stop:** the session hands off, with its state written into this ticket, when one of these
  holds:
  - the outside consumer check cannot run offline after the workspace's build;
  - a test of the adapter still fails on the release's agent after three attempts at the same
    cause;
  - a document or a check of the template asks for a change outside this ticket's paths.
