# Ticket: Decide whether the test run of the hub feature alone stays while the hub is on hold

## What to build

`scripts/check-build.sh` runs the tests of `imedge-node` once with `--no-default-features
--features edge` and once with `--features hub`, besides the default build; each run builds the
node's crate graph again. ARC-roles-by-composition §5 lets Cargo features select the adapters of a
role, but no code reads `cfg(feature = "hub")` yet, and the store, RRD, compat, PHP-hub, and PKI
adapters are built into every role (`crates/imedge-node/Cargo.toml`, `hub = []`). The hub of step 2
is on hold. The hub-alone run therefore tests the default composition minus the edge, at the cost
the timings of ticket 08 will show; the convention "A test that depends on the role checks what
the build carries" exists for it, and ticket 21's `migrate_php.rs` test assumed the edge role and
turned the run red once.

With the timings of ticket 08, the maintainer decides one of:

- the hub-alone run stays as it is;
- it runs only in CI, not in `check-all.sh`;
- it pauses until step 2 adds code behind the feature, and the convention pauses with it.

The session prepares the figures and the diff of each option and lands the one chosen.

## Acceptance criteria

- [ ] Given the timings of ticket 08, when the hand-off is read, then it names the seconds of the
      hub-alone run and every finding it made since 2026-11-13 (`git log` of red runs, review
      notes).
- [ ] Given the option the maintainer chose, when `scripts/check-all.sh` runs, then it passes,
      and `docs/CONVENTIONS.md` and `docs/ARCHITECTURE.md` say what runs.

## Read first

- Touches: `scripts/check-build.sh`, `.github/workflows/checks.yml`, `docs/CONVENTIONS.md`,
  `docs/ARCHITECTURE.md`
- ARC-roles-by-composition, *Decision*; OPS-rust-stable-cargo, *Decision*.

## Blocked by

- docs/plan/revision-2026-11-26/08-the-build-script-reports-the-seconds-of-each-step.md

## Mode

with the human: the choice weighs the cost of the checks against what ARC-roles-by-composition
asks of a role, which is the maintainer's decision.
