# Ticket: The clauses that the end of the copy of async-snmp left without a subject are restated

## What to build

[OPS-async-snmp-from-its-release](../../adr/OPS-async-snmp-from-its-release.md) superseded the ADR
on the patched copy. Three ADRs in force still decide on the copy in their *Decision*. Each of them
holds true elsewhere, but these clauses no longer match the system:

- [OPS-trap-socket-passed-by-systemd](../../adr/OPS-trap-socket-passed-by-systemd.md):
  - Its clause 3, last bullet, clears `SO_REUSEADDR` as the superseded ADR on the copy decided.
    OPS-async-snmp-from-its-release §6 now decides the same thing.
  - Its clause 4, third bullet, asks for each notification receiver to be built on a duplicate of
    the socket. The receiver builds no notification receiver and no duplicate now. The successor's
    *Consequences* say that this bullet binds nothing.
  - Its clause 5 in full is about `vendor/async-snmp`, its comments, and `vendor/NOTICE.md`, none
    of which exists.
- [OPS-protocol-crates-here-under-mit](../../adr/OPS-protocol-crates-here-under-mit.md):
  - Its clause 3 keeps `publish = false` "while the SNMP crate needs a patched async-snmp". The
    condition has ended, and the successor's *Consequences* say that the bar "falls away".
    Whether the crates stay unpublished until their move (its clause 5) is not decided.
  - Its clause 7, third bullet, names "vendored or patched dependencies, async-snmp among them".
    The crate now has none.
  - The *Out of scope* list and the *Enforcement* name the patch. The *Enforcement* bullet "a
    protocol crate may be published while `[patch.crates-io]` names async-snmp" cannot fire now:
    the release test fails first on every patch entry that `async_snmp_patched` reads (ticket 03
    of this revision).
- [OPS-uncached-crate-check-on-instruction](../../adr/OPS-uncached-crate-check-on-instruction.md):
  - Its clause 3 names `scripts/check-outside-consumer.sh` as such a check. The check needs no
    uncached crate now, and a `[[check]]` table declares it, as its clause 4 asked.
  - The exception of its clause 1 covers no check of this project today.
  - Its *Out of scope* names the end of the patch, which the superseded ADR on the copy decided
    (its clause 14).

OPS-async-snmp-from-its-release §5 and OPS-async-snmp-from-its-release §6 also say again what
OPS-trap-socket-passed-by-systemd §3 says about `SO_REUSEADDR` on the taken socket.

The maintainer chooses the vehicle:

- a normalization by the skill `normalize`, which restates the ADRs in force and may delete the
  ADR whose exception covers nothing (NUC-decisions-are-proposed-then-accepted §8);
- one superseding ADR per ADR, through `propose-adr`;
- or the ADR of the move of the protocol crates to their own repository, which the spec named as
  next, and which supersedes OPS-protocol-crates-here-under-mit anyway (its clause 5).

The revision drafts no ADR, since which of these comes first is the maintainer's choice. Whatever
the vehicle, the maintainer must say whether `publish = false` stays until the move.

## The maintainer's decisions (2026-12-31)

- **The vehicle:** one superseding ADR per ADR, through `propose-adr`. Neither a normalization nor
  the ADR of the move of the protocol crates.
- [OPS-systemd-passes-one-trap-socket](../../adr/OPS-systemd-passes-one-trap-socket.md)
  supersedes OPS-trap-socket-passed-by-systemd. It drops the grounding of clause 3's last bullet
  in the ADR on the copy, the third bullet of clause 4, and clause 5.
  OPS-async-snmp-from-its-release §6 decides the clear of `SO_REUSEADDR` on the taken socket.
- [OPS-protocol-crates-here-unpublished](../../adr/OPS-protocol-crates-here-unpublished.md)
  supersedes OPS-protocol-crates-here-under-mit. `publish = false` stays until the protocol crates
  move to a repository of their own, and the reason is no longer the patch. It drops the copy from
  clause 7's third bullet, from the *Out of scope*, and from the *Enforcement*. Its *Enforcement*
  lists the case "a protocol crate may be published" in place of the case of the patch, which
  ticket 03 of this revision holds in the test.
- [OPS-uncached-crate-check-runs-offline](../../adr/OPS-uncached-crate-check-runs-offline.md)
  supersedes OPS-uncached-crate-check-on-instruction. It keeps the exception for a later check
  that needs a crate no build of the workspace fetches. It names neither
  `scripts/check-outside-consumer.sh` as such a check nor the end of the patch. The old clause 4
  is its clause 3.
- No other decision changes. Every other clause carries over unchanged in meaning.
- The three successors are proposed. The maintainer flips the three old ADRs on acceptance and
  moves their citations by `nuc remap` in the same change; this ticket lands with that change.

## Acceptance criteria

- [ ] Given the restated record, when `nuc check` runs, then it passes, and no ADR in force cites
      the ADR on the copy, which OPS-async-snmp-from-its-release superseded, in its *Decision*.
- [ ] Given the restated record, when a reader looks for `vendor/` in the *Decision* of an ADR in
      force, then none names it.
- [ ] Given the restated OPS-protocol-crates-here-under-mit, when its *Enforcement* is read, then
      each case it lists can fire on a tree that this record allows.

## Read first

- Touches: `docs/adr/OPS-trap-socket-passed-by-systemd.md`,
  `docs/adr/OPS-protocol-crates-here-under-mit.md`,
  `docs/adr/OPS-uncached-crate-check-on-instruction.md`, `docs/adr/README.md` (the index), and the
  citations a renumbering moves.
- NUC-decisions-are-proposed-then-accepted §6 and NUC-decisions-are-proposed-then-accepted §8; the
  skills `normalize` and `propose-adr`.
- OPS-async-snmp-from-its-release, *Consequences*.

## Blocked by

- None (can start immediately)

## Mode

with the human: the maintainer decides ADRs (OPS-claude-code-splits-reviews §12), chooses the
vehicle, and decides whether the crates stay unpublished until their move.

Review: own.
