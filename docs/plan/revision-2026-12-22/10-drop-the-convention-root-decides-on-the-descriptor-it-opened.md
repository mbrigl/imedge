# Ticket: Drop the convention *Root decides on the descriptor it opened*

## What to build

The entry *Root decides on the descriptor it opened* of `docs/CONVENTIONS.md` now reads only
"the ADR SEC-root-gives-what-it-made decides it". A convention holds the judgement calls where no
check and no ADR decides ([NUC-documents-are-fixed §6](../../adr/NUC-documents-are-fixed.md)).
The ADR binds every path its *Applies to* names, and the binding ADRs sensor lists it for each of
them. So the entry tells a session nothing the sensor does not, and since the revision of
2026-12-12 it prevented nothing: every review finding on root's files in pull requests #27 to #30
cited the ADRs, not the entry. The design revision proposes at least one rule to drop
([NUC-design-is-revised §7](../../adr/NUC-design-is-revised.md)).

SEC-root-gives-what-it-made names the entry in its *Context* and *Sources*, as the lesson that led
to it. That stays true as history, and the ADR keeps its text.

This ticket deletes the entry. No check, ADR clause, or criterion cites it as a rule.

## Acceptance criteria

- [ ] Given the change, when `git grep -n 'Root decides on the descriptor'` runs, then it finds
      only the two lines of SEC-root-gives-what-it-made.
- [ ] Given the change, when `scripts/check-docs.sh` runs, then it passes.

## Read first

- Touches: `docs/CONVENTIONS.md`.
- [NUC-documents-are-fixed §6](../../adr/NUC-documents-are-fixed.md),
  [NUC-design-is-revised §7](../../adr/NUC-design-is-revised.md).

## Blocked by

- None (can start immediately)

## Mode

with the human: the human decides which rule goes
([NUC-design-is-revised §7](../../adr/NUC-design-is-revised.md)).
