# Ticket: Q-5 names the deviations that the contract records against the edge node

## What to build

A drafted change of the specification, which the maintainer decides
([NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md)).

Q-5 of `docs/SPECIFICATION.md` reads: "the compatibility contract suite, recorded against the PHP
node, passes in every release against the Rust edge node until the hub has switched in step 2, and
against the hub's local socket in MySQL mode, but for the deviations the hub's tests record, for
as long as the MySQL mode exists."

Since ticket 06 of takeover-hardening (491688fd), the suite holds the case "a table past the bound
of an answer" of `crates/imedge-contract-tests/cases/snmp.scenario.json`. It is a deviation of the
edge node, not of the hub, and the PHP node's answer in it is written by hand from the PHP code,
not recorded: no bench agent holds such a table. The maintainer chose this on 2026-12-09
(option 1 of the ticket). Q-5 names neither a deviation of the edge node nor a case that is not
recorded. Its text no longer says what the tests decide. The whole-branch review named the case's
variable `largeDeviceAddress`, which no hand run of the suite sets, as a lesser finding left to the
maintainer; ticket 10 of this revision takes that part up.

Draft, for the maintainer to take, change, or decline:

> **Q-5** — Compatibility: the compatibility contract suite, recorded against the PHP node, passes
> in every release against the Rust edge node until the hub has switched in step 2, and against
> the hub's local socket in MySQL mode, for as long as the MySQL mode exists. A case of the suite
> may record a deviation, with its reason, where the maintainer chose it: against the edge node,
> where the PHP node's answer would end a peer link, and against the hub. A case whose answer of
> the PHP node no recording can hold says so and is written from the PHP code it cites.

The accepted ADRs it would move:
[API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md) (what the compat RPC
answers), [API-mysql-hub-serves-local-socket](../../adr/API-mysql-hub-serves-local-socket.md)
(the deviations of the hub), and
[ARC-composition-roots-only-wire](../../adr/ARC-composition-roots-only-wire.md),
whose Context rests Q-5 on the comparison of the shadow operation. The session reads each against
the new text and names any clause that would need a superseding ADR. Two files cite Q-5 with a
`Verifies:` marker today, `crates/imedge-hub/tests/local_socket.rs` and
`crates/imedge-contract-tests/rust-hub.py`; none of the runs against the edge node does.

## The maintainer's choice

The session writes the text into `docs/SPECIFICATION.md` on its branch, and the maintainer's merge
lands it, as the maintainer said on 2026-12-11. The draft, taken as it stands on 2026-12-11. The
session reads the three ADRs it names against the text; where one contradicts it, a `proposed`
superseding ADR comes first and the specification waits for it.

## Acceptance criteria

- [ ] Given the draft, when the maintainer has decided, then `docs/SPECIFICATION.md` holds the
      text the maintainer chose.
- [ ] Given the new text, when `scripts/check-traceability.sh` runs, then every `Verifies:` marker
      of Q-5 still names a test that decides the text, and the new deviation case cites it.
- [ ] Given an accepted ADR that the new text contradicts, when the session finds it, then a
      `proposed` superseding ADR stands beside the change, and the specification waits for it.

## Read first

- Touches: `docs/SPECIFICATION.md` (Q-5 alone), and
  `crates/imedge-contract-tests/cases/snmp.scenario.json`
  where a marker moves.
- `docs/SPECIFICATION.md`, Q-5; the contract case "a table past the bound of an answer".
- [NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md),
  [NUC-decisions-are-proposed-then-accepted §7](../../adr/NUC-decisions-are-proposed-then-accepted.md).

## Blocked by

- None (can start immediately)

## Mode

with the human: the specification is the maintainer's, and only the maintainer changes it.
