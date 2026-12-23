# Ticket: One decision says what a command run as root does with files

## What to build

Eight accepted ADRs under `docs/adr/`, dated 2026-12-13 and 2026-12-14 in pull requests #27 to
#30, decide how the commands of the edge's program and the hub that run as root reach files,
sockets, and helpers:

- `SEC-root-gives-what-it-made`;
- `SEC-root-refuses-world-writable-directories`;
- `SEC-root-checks-helper-peers`;
- `SEC-root-refuses-third-user-directories`;
- `SEC-root-walks-named-paths`;
- `SEC-root-walks-to-the-configuration`;
- `SEC-rrdtool-reaches-rrdcached-without-root`;
- `SEC-mesh-commands-refuse-root`.

Each is true on its own, and the set says one thing: a command run as root reaches only what it
walked to through descriptors it opened, refuses a way that another user could change, and gives
the service user only what it made. Each later ADR left an earlier one stale, which no ADR may
correct after its merge
([NUC-decisions-are-proposed-then-accepted §6](../../adr/NUC-decisions-are-proposed-then-accepted.md)):

- the *Enforcement* of SEC-root-gives-what-it-made says that the source test passes "three calls
  by name", which no longer holds;
- SEC-root-refuses-world-writable-directories names backlog entries that are deleted;
- SEC-mesh-commands-refuse-root narrows SEC-root-walks-to-the-configuration without superseding
  it, and the fourth review of #30 sent back that it did not say so;
- the first review of the whole branch of #29 found that an ADR claimed every access of root by
  path, which was false, as a must-fix.

Every one of those pull requests left the stale lines to the next normalization. The design
revision names such a set as a candidate for one superseding ADR
([NUC-adrs-are-named-by-category §4](../../adr/NUC-adrs-are-named-by-category.md)).

The session puts two ways to the human:

- **A consolidating ADR.** One `SEC-` ADR supersedes the eight, by the skill `propose-adr`. It
  restates their clauses in one numbered list with today's *Applies to*, and its *Enforcement*
  names the tests the eight cite. Its acceptance moves the `Verifies:` markers by the map of
  the skill `propose-adr`, on the acceptance of a superseding ADR.
- **The next normalization.** The record stays as it is until the human asks for a normalization,
  which restates the eight with the rest
  ([NUC-decisions-are-proposed-then-accepted §8](../../adr/NUC-decisions-are-proposed-then-accepted.md)).

The code does not change.

## Acceptance criteria

- [ ] Given the human's choice of a consolidating ADR, when the session ends, then a `proposed`
      ADR supersedes the eight, `scripts/check-docs.sh` and `scripts/sensor-plain-rules.sh
      --require` pass on it, and its hand-off names each clause of the eight with the clause of
      the successor that carries it, or the reason it goes.
- [ ] Given the human's choice of the normalization, when the session ends, then this ticket is
      deleted and the hand-off names the choice.

## Read first

- Touches: `docs/adr/` (the eight ADRs and the index), and, on acceptance, the `Verifies:` markers
  under `crates/` that cite them.
- The eight ADRs in full, and
  [NUC-adrs-are-named-by-category §4](../../adr/NUC-adrs-are-named-by-category.md).
- The skills `propose-adr` and `normalize`.

## Blocked by

- None (can start immediately)

## Mode

with the human: whether to consolidate is the human's choice, and the skill `propose-adr`
interrogates the human first.
