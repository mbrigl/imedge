# Ticket: Q-4 names where a credential may go

## What to build

Q-4 of `docs/SPECIFICATION.md` reads: "SNMP credentials never appear in logs and are never stored in
plain text on a node." The mesh-hardening spec named Q-4 as served by the allowed networks, and 13
test markers that the mesh-hardening tickets added cite `Verifies: Q-4` for a node that sends a
stored credential only to an address inside the networks the operator allows. Q-4's text says
nothing of where a node sends a credential, so those tests decide what the criterion does not state.
The spec named Q-6 for the memory a peer link may cost, which Q-6's text does not name either.

The design revision of 2026-11-28 drafts a change of the specification for the maintainer: Q-4 adds
that, once an operator names the allowed networks, a node sends a credential to no address outside
them; and, at the maintainer's choice, Q-6 names a bound on the memory of one peer link. The draft
wording, for the maintainer to change or decline:

> - **Q-4** — Confidentiality of credentials: SNMP credentials never appear in logs, are never
>   stored in plain text on a node, and, once an operator names the allowed networks of a node, are
>   sent to no address outside them.

The draft names every accepted ADR whose basis it moves: SEC-mtls-node-identity-roles and
API-mixed-operation-compatible are the candidates to weigh. The maintainer lands it or declines it
(NUC-documents-are-fixed clause 2).

## Acceptance criteria

- [ ] Given the draft, when the maintainer reads it, then it states the new wording of Q-4, and of
      Q-6 where proposed, and the accepted ADRs it moves, or says that it moves none and why.
- [ ] Given the maintainer's decision, when the change lands, then the maintainer judges, marker by
      marker, that every `Verifies: Q-4` of the tree cites a criterion whose text states what its
      test decides, and `scripts/check-traceability.sh` passes.

## Read first

- Touches: `docs/SPECIFICATION.md`
- `docs/SPECIFICATION.md`: Q-3, Q-4, Q-6, and the threats.
- NUC-documents-are-fixed clause 2 and NUC-decisions-cite-tests, *Decision*.
- `git grep -n 'Verifies: Q-4' -- crates`.

## Blocked by

- None (can start immediately)

## Mode

with the human: the specification is the maintainer's, and the session drafts the change but never
lands it (NUC-documents-are-fixed clause 2).
