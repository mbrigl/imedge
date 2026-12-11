# Ticket: The convention of PHP-hub commits of their own becomes a check or goes

## What to build

The convention *PHP-hub work in commits of its own* of `docs/CONVENTIONS.md` says that a change to
`crates/imedge-adapter-php-hub/`, `crates/imedge-php-schema/`, or `crates/imedge-adapter-php-mysql/`
stands in commits apart from generic changes, with the crate's scope. The maintainer decided it on
2026-11-21, and [ARC-php-schema-in-shared-crate](../../adr/ARC-php-schema-in-shared-crate.md) names
it among its follow-ups.

It prevented nothing in takeover-hardening. Four of its nine ticket commits mixed a PHP-hub crate
with generic code, under a generic scope, and no review named it:

- 1e8a49d2 `fix(migrate-php)`: `imedge-adapter-php-hub` and the tests of `imedge-node`;
- 60eb364b `fix(hub)`: `imedge-adapter-php-mysql`, `imedge-hub`, and the README;
- 491688fd `fix(compat)`: `imedge-adapter-compat` and `imedge-adapter-php-hub`;
- 555b8a54 `test(hub)`: `imedge-adapter-php-hub` and `imedge-node`.

A rule in prose is the fallback for what no check can decide
([`AGENTS.md` §5](../../../AGENTS.md#5-quality-bar--definition-of-done)), and this one a check can
decide over the commits of a range. Since an ADR names the convention, it goes only as
the maintainer decides. Options to put to the maintainer:

1. Keep it, and add a check over the commits of the branch, `main..HEAD`: it fails on a commit
   that touches a PHP-hub path and a path outside them and outside the commit's tests and docs, or
   whose scope is not the crate's.
2. Drop it, because the history of a ticket's commit names its scope well enough, and record that
   ARC-php-schema-in-shared-crate's follow-up is no longer carried. Where the maintainer reads the
   follow-up as binding, a `proposed` ADR that supersedes it comes first.

## The maintainer's choice

Option 2, chosen on 2026-12-11: the convention goes, and the record says that the follow-up of
ARC-php-schema-in-shared-crate is no longer carried.

## Acceptance criteria

- [ ] Given the maintainer's choice, when the ticket starts, then the choice stands in this file.
- [ ] Given option 1, when the check runs over a range with a commit like 555b8a54, then it fails
      and names the commit and the paths; over a range whose PHP-hub commits stand apart, it
      passes. Its cases stand in a table.
- [ ] Given option 1, when `scripts/check-all.sh` runs on a branch, then it runs the check.
- [ ] Given option 2, when the ticket lands, then the entry is gone from `docs/CONVENTIONS.md`,
      and nothing cites it.

## Read first

- Touches: `docs/CONVENTIONS.md`, and under option 1 a new check under `scripts/` with its table
  and self-test, two `run` lines in `scripts/check-all.sh` (the check and its self-test), and
  the two matching steps in `.github/workflows/checks.yml`, which `docs/check-lists` keeps in
  step.
- [ARC-php-schema-in-shared-crate](../../adr/ARC-php-schema-in-shared-crate.md), its
  *Consequences*; [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md).
- `docs/CONVENTIONS.md`: *PHP-hub work in commits of its own*, *A check's cases are a table*.

## Blocked by

- None (can start immediately)

## Mode

with the human: the maintainer decided the convention, and an ADR names it. After the choice,
option 1 may run unattended under the conditions of
[`AGENTS.md` §4](../../../AGENTS.md#4-working-style), with the stop at a check that
needs a change to a hook the template pins.
