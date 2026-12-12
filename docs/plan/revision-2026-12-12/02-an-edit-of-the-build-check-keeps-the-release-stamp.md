# Ticket: An edit of the build check keeps the stamp of the static release step

## What to build

A local run of `scripts/check-build.sh` skips its step "Static release binaries" where the stamp
`target/check-build-static-release.stamp` holds the digest of the step's inputs. `RELEASE_INPUTS`
lists `scripts/check-build.sh` itself. So every edit of the script, a comment included, misses
the stamp, and the next local run builds `imedge`, `imedge-hub`, `imedge-shadow-compare`, and the
hub with its feature `mysql` for both musl targets again: about 10 to 15 minutes.

Ticket 05 of backlog-defects-hygiene edited the build check, and its two runs of
`scripts/check-all.sh --changed` took 1229 s and 1372 s, against 585 s to 599 s for the runs of
ticket 04 that skipped the step. Ticket 08 changed manifests and paid the same (1462 s and 1394 s);
that cost stays, since a manifest is a true input of the step. The second review of ticket 05
named the cause, and the backlog entry
`check-build-is-its-own-release-input` recorded it. This ticket deletes that entry. CI builds the
release binaries on every run (`--static-release`), so a narrower digest loses nothing there.

This ticket makes the digest cover only what the release step runs. The way is the session's to
choose, and the hand-off says why:

- the digest takes the step's own functions and the lists it reads from the script, instead of
  the whole file; or
- the step moves into a script of its own that `RELEASE_INPUTS` names in place of
  `scripts/check-build.sh`.

A change of a manifest, of the lockfile, of a `build.rs`, of `.cargo`, or of the toolchain still
misses the stamp, as today.

## Acceptance criteria

- [ ] Given a copy whose stamp holds the digest of the last pass, when a line of the build check
      outside the release step changes and the script runs without `--static-release`, then it
      skips the release binaries with `[build/release:skipped]`; the case is a case of
      `scripts/test-check-build.sh`.
- [ ] Given the same copy, when a line the release step runs changes, such as the list of release
      binaries or the build command, then the next run builds the release binaries; the case is
      a case of `scripts/test-check-build.sh`, and it fails against a digest that leaves the step
      out.
- [ ] Given the existing release cases of `scripts/test-check-build.sh`, when it runs, then each
      passes unchanged, or the hand-off names the reason for each one that changed.
- [ ] Given the change, when `scripts/check-all.sh --changed` runs twice in a row, then the hand-off
      names both times, and the second skips the release binaries.

## Read first

- Touches: `scripts/check-build.sh` (`RELEASE_INPUTS`, `release_digest`, `static_release`, and
  its header), `scripts/test-check-build.sh` (the release cases), `docs/ARCHITECTURE.md` (part
  *Build script*).
- The backlog entry `check-build-is-its-own-release-input`, deleted by the commit that filed this
  ticket: `git show ac0916e3^:docs/backlog/check-build-is-its-own-release-input.md`.
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md) and
  [OPS-cargo-tests-name-all-failures](../../adr/OPS-cargo-tests-name-all-failures.md): header,
  *Decision*, *Enforcement*.
- `docs/CONVENTIONS.md`: *A self-test asserts what it builds*, *A check's cases are a table*.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Its criteria are decided by cases of `scripts/test-check-build.sh`.
- Its scope is the build check and its self-test, and a wrong result costs one revert.
- It touches nothing OPS-claude-code-human-merges keeps with the human.
- A wrong digest shows in the self-test, and CI builds the release binaries on every run anyway.
- The stop: where the digest of the step's functions needs a parser of bash beyond `sed` or
  `awk`, and the move to a script of its own would change what CI runs, the session hands off
  with both options measured.
