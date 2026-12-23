# OPS-claude-code-splits-reviews: Claude Code works the plan in one run, a ticket of a protected part gets a review of its own, the others share the review of the branch, a human merges at the end

- **Status:** 🟢 accepted
- **Date:** 2026-12-11
- **Deciders:** Project maintainer
- **Applies to:** every change and every session in this repository
- **Extends:** NUC-main-only-via-pr §2, NUC-main-only-via-pr §5
- **Narrows:** NUC-large-work-is-planned §4
- **Role:** harness

## Context

Large work is planned as tickets for coding agents under `docs/plan/`. The Dev Container ships the
Claude Code extension. One maintainer runs the project and has no time to merge each ticket. The
maintainer asks for a plan to be worked in one run without interruption, and to review the result
once at the end.

A review of each ticket makes the run wait after every ticket, against that request. One review
of the whole `feat/` branch lets the run go on, and it finds the defects that block a merge. It
has two weaknesses:

- A defect of a ticket in a protected part reaches later tickets before any review sends it back.
- A rebase of the whole branch can make findings of its own, which reviews of single tickets
  would not meet.

The specification protects credentials, the trust model of the mesh, and tenant isolation
([Threats & Forbidden Actions](../SPECIFICATION.md#threats--forbidden-actions)). Clause 8 names
the tickets that touch those parts, and clause 9 asks for a review against the threats there. The
split of clause 3 puts the reviews of single tickets there and nowhere else. The plan marks each
ticket when it cuts it, and the review of the branch checks the mark. A ticket without a mark
falls on the side of the review of its own.

[NUC-main-only-via-pr §5](NUC-main-only-via-pr.md) lets a branch reviewed per
[`AGENTS.md` §5](../../AGENTS.md#5-quality-bar--definition-of-done) integrate on a `feat/` branch.
For a ticket that shares the review of the branch, that review of the whole `feat/` branch at its
head is its review. This ADR therefore extends NUC-main-only-via-pr §5.

## Decision

We will let Claude Code work a plan in one run on a `feat/` branch, reviewed as clause 3 splits
it, and let a human merge.

1. A dispatching session claims the tickets of the frontier.
2. Claude Code implements each ticket in a fresh session of its own.
3. A fresh Claude Code session reviews by the `review` skill, as each ticket's mark of clause 14
   says.
   - A ticket marked `Review: own` gets a review of its own. The review must be judged before the
     ticket's branch is rebased onto the `feat/` branch, or, under clause 13, before the next
     ticket starts.
   - The tickets marked `Review: shared` share one review of the whole `feat/` branch at its head.
   - For each ticket that shares it, the review of the branch is the review that
     NUC-main-only-via-pr §5 asks of a branch integrated on the `feat/` branch.
   - The review of the branch must check the stop and the acceptance criteria of each ticket that
     shares it.
   - The review of the branch must check that each ticket's mark of clause 14 is right.
4. The human's instruction to start the run is a standing instruction for these local actions
   of the dispatching session:
   - the rebase of a ticket branch onto the `feat/` branch and the fast-forward of the `feat/`
     branch to it, as clause 3 allows;
   - the rework of a ticket branch that its review asks for;
   - the removal of a finished worktree and the deletion of a ticket branch the `feat/` branch
     holds.
   The standing instruction covers no push and no `gh` command.
5. A human reads the pull request of the `feat/` branch and merges it.
6. At most two tickets are open in agent work at a time.
7. Two open tickets must share no path that their `Touches:` lines or their diffs name.
8. Tickets that touch peer links, certificates, credentials, tenant isolation, the compatibility
   contract, or data migration run unattended under this ADR.
9. The own review of such a ticket must check it against the threats of the specification.
10. The run must stop and hand off when one of these holds:
    - a ticket needs a decision that neither the specification nor an ADR covers;
    - a ticket needs a resource outside the Dev Container, such as a pilot site, real nodes, or an
      answer of the upstream project;
    - a review finds a defect that the implementing session fails to fix within two reworks;
    - `scripts/check-all.sh` stays red on the `feat/` branch.
11. The plan lies in the tree under `docs/plan/`.
12. The maintainer decides ADRs and changes to the specification.
13. While the maintainer has the plan worked in sequence, the dispatching session works one ticket
    at a time directly on the `feat/` branch.
    - It opens no ticket branch and no worktree for the ticket.
    - The ticket counts as claimed while the dispatch log under `.scratch/` names it as open.
    - The cap of clause 6 is then one ticket.
    - The own review of a ticket sees the range of the ticket's commits on the `feat/` branch.
    - The dispatching session must not start the next ticket before the own review of an open
      ticket marked `Review: own` is judged.
    - After a ticket marked `Review: shared` lands, the dispatching session may start the next
      ticket without a review.
14. The plan must mark each ticket when it plans the ticket.
    - The mark is a line `Review: own` or `Review: shared` in the ticket's *Mode* section.
    - The plan must mark `Review: own` each ticket that touches anything clause 8 names.
    - A ticket without a mark counts as marked `Review: own`.
15. The implementing session must check its ticket's stop itself. It must name in the ticket's
    section of the hand-off whether the stop fired.
16. The split of clause 3 holds for every run on a `feat/` branch, without a word of the
    maintainer per run.

**Out of scope:** which model version each session uses, and more than two parallel tickets.

## Latitude

- The plan form, tree or issues:
  [backlog entry](../../.agents/skills/propose-adr/concepts/backlog.md).
- A cap above two, by a new ADR once the run has proven itself.
- Ticket branches and worktrees again, on the maintainer's word, without a new ADR: clause 13
  then no longer holds.

## Alternatives considered

- **A fresh review of each ticket before it lands, and no next ticket before the review of the
  open one is judged**, an earlier decision — the run waits for a review after every
  ticket, against the maintainer's request for one run. A run that keeps to the request then
  breaks its harness ADR.
- **One review of the branch for every ticket, on the maintainer's word per run** — a defect of a
  protected part is then sent back by no review before the next ticket builds on it. A word per
  run leaves the same conflict to each run.
- **The dispatching session marks each ticket when the run starts** — the mark then rests on the
  session that wants the run to go on. The plan marks it when it cuts the ticket, and the review
  of the branch checks it.
- **A human merges each ticket** — the maintainer cannot keep up; the run would stall after each
  ticket.
- **Stop at every security-relevant ticket** — about half of the tickets touch peer links,
  credentials, tenants, or the compatibility contract; the run would stop that often.
- **One ticket at a time** — a long ticket holds up the critical path while it runs, and the
  maintainer asked to work in parallel.
- **More than two parallel tickets** — review of migration slices against the PHP behaviour is the
  bottleneck; more parallel work collides on the shared crates.
- **A ticket branch per ticket while the work runs in sequence** — the claim of
  NUC-large-work-is-planned §4 protects parallel sessions. With one ticket open there is none to
  protect, and the maintainer asked to work directly on the `feat/` branch.
- **Plan in GitHub issues** — the tickets carry acceptance criteria that reviewers read with the
  code; the tree keeps them together.

## Sources / Prior art

- [Harness catalogue entry](../../.agents/skills/propose-adr/concepts/harness.md)
- [Integration branches](../../CONTRIBUTING.md#integration-branches)
- The hand-off of pull request #16, its *Doubts* and *Review*, and the report of the review of its
  whole branch: a run whose tickets shared one review of the branch.

## Consequences

- Positive: the plan progresses without waiting for the maintainer.
- Positive: a run waits for a review only after a ticket of a protected part, and a defect there
  is sent back before the next ticket builds on it.
- Positive: a run keeps to its harness ADR and to the maintainer's request for one run at once.
- Negative / trade-offs: security-relevant code reaches the `feat/` branch with an agent review
  only; the human review at the end is large and must cover the trust model, credentials, and
  tenant isolation in depth.
- Negative / trade-offs: a mistake in a ticket marked `Review: shared` can carry through later
  tickets before the review of the branch or a human sees it.
- Negative / trade-offs: the review of the branch is larger than a review of one ticket, and a
  rebase of the whole branch can make findings of its own.
- Negative / trade-offs: a wrong mark is found only by the review of the branch, after the
  ticket has landed.
- Follow-ups: a second maintainer and code owners per part of the system.
- Follow-ups: the ticket template of the `plan-feature` skill has no line for the mark. The
  template ships that skill, so the line is a finding about the template for the next design
  revision. Until then the plan writes the line by hand.
- Follow-ups: a sensor that names each ticket under `docs/plan/` without a mark.
- Follow-ups: the `work-tickets` skill sends each ticket to a review of its own, when it starts
  the sessions in parallel and when a branch is finished. The template ships that skill, so its
  review step is a finding about the template for the next design revision.

## Enforcement

**Not mechanically decidable:** who reviews, when a review is judged, and what runs unattended
is a matter of process. The branch rules of `main`, the review step of the pull request template,
and the hand-off of each ticket on the `feat/` branch carry it. The review of the branch reads
each ticket's mark against what the ticket touches.
