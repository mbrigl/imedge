# Ticket: A check fails on a new ADR whose Applies to names a path without backticks

## What to build

`scripts/sensor-binding-adrs.sh` reads a path of an ADR's *Applies to* only where it stands in
backticks; the rest is prose that the session matches by hand. Twelve ADRs in force of this
project name paths without backticks, among them
[OPS-cargo-tests-name-all-failures](../../adr/OPS-cargo-tests-name-all-failures.md) ("Cargo.toml,
…, and scripts/check-build.sh"),
[ARC-composition-roots-only-wire](../../adr/ARC-composition-roots-only-wire.md)
("all crates under crates/"), and [SEC-no-system-libraries](../../adr/SEC-no-system-libraries.md).
So `scripts/sensor-binding-adrs.sh --path scripts/check-build.sh` lists only
NUC-checks-are-bash.

The plan of takeover-hardening missed OPS-rust-stable-cargo §6, so ticket 09 changed the test
command that the clause fixed without latitude. Its *ADR impact* named NUC-checks-are-bash alone
for the ticket. Round 1 of the whole-branch review found it as must-fix 2. A maintainer's
decision and a superseding ADR, OPS-cargo-tests-name-all-failures, followed. Its *Applies to*
again names its paths without backticks.

This ticket adds a check over the ADR files a change adds or changes under `docs/adr/`. It fails
where an item of the *Applies to* line, split at commas and "and", names a tracked path, a path
with a `/`, or a file name with an extension, outside backticks. The accepted ADRs stay as they
are
([NUC-decisions-are-proposed-then-accepted §6](../../adr/NUC-decisions-are-proposed-then-accepted.md)):
the hand-off lists them for a normalization, which only the human starts. Where the template
ships the same rule in a release, the check goes again.

## Acceptance criteria

- [ ] Given a new ADR whose *Applies to* reads "deny.toml and the build script", when the check
      runs on the change, then it fails and names the ADR and `deny.toml`.
- [ ] Given a new ADR whose *Applies to* reads "`deny.toml` and the build script", when the check
      runs, then it passes.
- [ ] Given an accepted ADR that the change leaves unchanged and that names a bare path, when the
      check runs, then it passes; its self-test holds such a case.
- [ ] Given the check's cases, when its self-test runs, then it reads them from a table.
- [ ] Given `scripts/check-all.sh`, when it runs, then it runs the check.

## Read first

- Touches: a new check under `scripts/` with its table and self-test, two `run` lines in
  `scripts/check-all.sh` (the check and its self-test), and the two matching steps in
  `.github/workflows/checks.yml`, which `docs/check-lists` keeps in step. Those lines are no stop,
  as for ticket 03 of this revision. Tickets 03, 04, 05, and 11 touch both files, so they run one
  after the other.
- `scripts/sensor-binding-adrs.sh`, its header, for what counts as a path; `docs/adr/template.md`,
  its paragraph on *Applies to*.
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md);
  [NUC-decisions-are-proposed-then-accepted §5, §6](../../adr/NUC-decisions-are-proposed-then-accepted.md).
- `docs/CONVENTIONS.md`: *A check's cases are a table*, *A self-test asserts what it builds*.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The self-test decides every criterion.
- The scope is one new check; a wrong result costs one revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) keeps with the
  human, and fits under the cap of clause 6.
- A wrong result shows as a red check-all on a change that adds no ADR; the revert undoes it.
- Stop: when the check needs to change a file the template ships, such as
  `scripts/sensor-binding-adrs.sh` or `docs/adr/template.md`, the session hands off instead.
