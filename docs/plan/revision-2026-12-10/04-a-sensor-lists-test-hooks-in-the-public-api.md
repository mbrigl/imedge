# Ticket: A sensor lists the public functions that only tests call

## What to build

The convention *A hook for tests stays out of the public API* has not prevented the mistake it
names. A store review of 2026-11-27 found `RedbStateStore::keeping` and `MetricQueue::measurements`
public. In takeover-hardening, ticket 08 made `Mesh::with_answers_share` of
`crates/imedge-adapter-php-hub/src/link.rs` public, so any production crate could set a share of
passed-on answers below the default. The ticket's stop named exactly that case, and the session
went on. Round 1 of the whole-branch review sent it back as a must-fix, and the rework put it
behind the feature `testing`.

A check cannot decide this exactly: a public function may serve another crate of the workspace,
a trait, or a macro. A sensor can list the candidates. This ticket adds a sensor that reports each
`pub fn` under `crates/*/src/` that no `#[cfg(feature = "testing")]` or `#[cfg(test)]` guards, and
whose name occurs in the workspace only in its own definition, under `crates/*/tests/`, in
`#[cfg(test)]` modules, or in `src/testing.rs` files. It reports and never fails
([NUC-checks-are-bash §4](../../adr/NUC-checks-are-bash.md)). The convention names it, so that a
reviewer runs it on the range of a change; the `review` skill, which the template ships, stays as
it is. The backlog entry `docs/backlog/php-peer-types-held-for-tests-alone.md` names the same
smell, and the human decides whether this ticket takes it up.

## Acceptance criteria

- [ ] Given a copy of the tree in which `with_answers_share` is public without its `cfg`, when the
      sensor runs on it, then it lists the function with its file and line.
- [ ] Given the tree at the ticket's base, when the sensor runs, then it lists what it finds, and
      the hand-off judges each listed function: a hook to move, which becomes a backlog entry, or
      a false finding with its reason.
- [ ] Given a public function that another crate's `src/` calls, or one under a `testing` feature,
      when the sensor runs, then it does not list it.
- [ ] Given the sensor's cases, when its self-test runs, then it reads them from a table.
- [ ] Given `docs/CONVENTIONS.md`, when the ticket lands, then the entry *A hook for tests stays
      out of the public API* names the sensor.

## Read first

- Touches: a new sensor under `scripts/` with its table and self-test, `docs/CONVENTIONS.md`, and
  the lines that join the sensor to `scripts/check-all.sh` and `.github/workflows/checks.yml`.
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md).
- `docs/CONVENTIONS.md`: *A hook for tests stays out of the public API*, *A check's cases are a
  table*, *A self-test asserts what it builds*.
- The feature `testing` of `crates/imedge-adapter-pki/Cargo.toml` and of
  `crates/imedge-adapter-php-hub/Cargo.toml`, as the pattern the sensor accepts.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The self-test decides criteria 1, 3, and 4; criterion 2 is the hand-off's list.
- The scope is one new sensor and one entry of the conventions; a wrong result costs one revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) keeps with the
  human, and fits under the cap of clause 6.
- A sensor fails nothing, so a wrong result shows only as a wrong list; the revert undoes it.
- Stop: when the sensor lists more than 30 functions at the base, most of them false, the session
  hands off with the list instead of tuning the heuristic on.
