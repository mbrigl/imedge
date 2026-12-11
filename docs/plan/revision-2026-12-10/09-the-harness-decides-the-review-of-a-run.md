# Ticket: The harness ADR decides whether one review of the branch may stand in for each ticket's

## What to build

A decision for the maintainer, which the `propose-adr` skill develops with the maintainer.

[OPS-claude-code-human-merges §3](../../adr/OPS-claude-code-human-merges.md) has a fresh session
review each ticket before it lands. Clause 13 says that the dispatching session must not start the
next ticket before the review of the open one is judged. The maintainer asked for one run and a
single review at the end, and the ADR's own Context records that request for the human's review.
In takeover-hardening the eight tickets landed one after the other with no review of their own.
One fresh-context review of the whole branch then ran, three rounds up to the cap, and stood in
for them. Round 1 of that review found it as must-fix 4, and the hand-off left the call to the
maintainer. Nothing in the record says whether that suffices, so the next run meets the same
conflict.

The evidence cuts both ways:

- For one review of the branch: the run went on without waiting, as the maintainer asked; the
  review of the whole branch found every defect that blocked the merge; three rounds sufficed.
- For a review per ticket: ticket 08's stop fired (a public constructor that production could
  call), and the session went on to ticket 09 instead of handing off. A review of ticket 08 would
  have sent it back before the next ticket started. Two rounds of the whole-branch review went to
  must-fixes that a rebase of the whole branch had made, which reviews of single tickets would not
  have met.

Options to put to the maintainer, by the `propose-adr` skill:

1. Keep clauses 3 and 13 as they stand; the next run reviews each ticket.
2. Supersede the ADR: on the maintainer's word for a run, one fresh-context review of the whole
   branch at its head stands in for the reviews of its tickets. The implementing session checks
   its ticket's stop itself and names it in the ticket's section of the hand-off; the review
   checks each ticket's stop and criteria.
3. Supersede the ADR with a split: tickets that clause 8 names (peer links, certificates,
   credentials, tenant isolation, the contract, data migration) get their own review; the rest
   share the review of the branch.

## The maintainer's choice

Option 3, chosen on 2026-12-11: a `proposed` ADR supersedes OPS-claude-code-human-merges with a
split. Tickets that clause 8 names get their own review; the rest share the review of the branch.

## Acceptance criteria

- [ ] Given the options, when the maintainer has chosen, then either this file records option 1
      and its reason, or a `proposed` ADR that supersedes OPS-claude-code-human-merges stands with
      its index row, by the `propose-adr` skill.
- [ ] Given a `proposed` ADR, when `scripts/check-docs.sh` and `scripts/sensor-plain-rules.sh
      --require` run, then both pass.
- [ ] Given the maintainer's acceptance, when the ADR flips, then the old ADR flips to superseded
      and its citations move, as the skill's section 5 says.

## Read first

- Touches: `docs/adr/` (a new ADR and its index row), where the maintainer chooses a supersession.
- [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md), in full;
  [NUC-large-work-is-planned §4](../../adr/NUC-large-work-is-planned.md);
  [NUC-main-only-via-pr §2](../../adr/NUC-main-only-via-pr.md).
- The *Review* and *Doubts* sections of the pull request of takeover-hardening (#16), and the
  review report it names.

## Blocked by

- None (can start immediately)

## Mode

with the human: the maintainer decides ADRs, and the `propose-adr` skill interrogates the
maintainer before it writes the record.
