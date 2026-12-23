# OPS-claude-code-human-merges: Claude Code works the plan in one run, a fresh session reviews each ticket, a human merges at the end

- **Status:** ⚪ superseded by [OPS-claude-code-splits-reviews](OPS-claude-code-splits-reviews.md)
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** every change and every session in this repository
- **Extends:** NUC-main-only-via-pr §2
- **Narrows:** NUC-large-work-is-planned §4
- **Role:** harness

## Context

The migration is planned as tickets for coding agents
([`rust-migration`](../plan/rust-migration/spec.md)). The specification protects credentials,
the trust model of the mesh, and tenant isolation
([Threats & Forbidden Actions](../SPECIFICATION.md#threats--forbidden-actions)). The Dev Container
ships the Claude Code extension. One maintainer starts the project and has no time to merge each
ticket. The maintainer asked for the plan to be worked in one run without interruption and to
review the result once at the end.

## Decision

We will let Claude Code work the tickets of a feature spec in one run on a `feat/` branch and let
a human merge the branch at the end.

1. A dispatching session claims the tickets of the frontier.
2. Claude Code implements each ticket in a fresh session of its own.
3. A fresh Claude Code session reviews each ticket by the `review` skill before it is rebased onto
   the `feat/` branch.
4. The human's instruction to start the run is a standing instruction for these local actions
   of the dispatching session:
   - the rebase of a reviewed ticket branch onto the `feat/` branch and the fast-forward of the
     `feat/` branch to it;
   - the rework of a ticket branch that its review asks for;
   - the removal of a finished worktree and the deletion of a ticket branch the `feat/` branch
     holds.
   The standing instruction covers no push and no `gh` command.
5. A human reads the pull request of the `feat/` branch and merges it.
6. At most two tickets are open in agent work at a time.
7. Two open tickets must share no path that their `Touches:` lines or their diffs name.
8. Tickets that touch peer links, certificates, credentials, tenant isolation, the compatibility
   contract, or data migration run unattended under this ADR.
9. The review of such a ticket must check it against the threats of the specification.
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
    - A review sees the range of the ticket's commits on the `feat/` branch.
    - The dispatching session must not start the next ticket before the review of the open one
      is judged.

**Out of scope:** which model version each session uses, and more than two parallel tickets.

## Latitude

- The plan form, tree or issues:
  [backlog entry](../../.agents/skills/propose-adr/concepts/backlog.md).
- A cap above two, by a new ADR once the run has proven itself.
- Ticket branches and worktrees again, on the maintainer's word, without a new ADR: clause 13
  then no longer holds.

## Alternatives considered

- **A human merges each ticket** — the maintainer cannot keep up; the run would stall after each
  ticket.
- **Stop at every security-relevant ticket** — about half of the tickets touch peer links,
  credentials, tenants, or the compatibility contract; the run would stop that often.
- **One ticket at a time** — the run started so; the baseline ticket ran for hours while the
  critical path waited, and the maintainer asked to work in parallel.
- **More than two parallel tickets** — review of migration slices against the PHP behaviour is the
  bottleneck; more parallel work collides on the shared crates.
- **A ticket branch per ticket while the work runs in sequence** — the claim of
  NUC-large-work-is-planned §4 protects parallel sessions; with one ticket open there is none to
  protect, and the maintainer asked on 2026-11-21 to work directly on the `feat/` branch.
- **Plan in GitHub issues** — the tickets carry acceptance criteria that reviewers read with the
  code; the tree keeps them together.

## Sources / Prior art

- [Harness catalogue entry](../../.agents/skills/propose-adr/concepts/harness.md)
- [Integration branches](../../CONTRIBUTING.md#integration-branches)

## Consequences

- Positive: the plan progresses without waiting for the maintainer.
- Negative / trade-offs: security-relevant code reaches the `feat/` branch with an agent review
  only; the human review at the end is large and must cover the trust model, credentials, and
  tenant isolation in depth.
- Negative / trade-offs: a mistake in an early ticket can carry through later tickets before a
  human sees it.
- Follow-ups: a second maintainer and code owners per part of the system.

## Enforcement

**Not mechanically decidable:** who reviews and what runs unattended is a matter of process. The
branch rules of `main`, the review step of the pull request template, and the hand-off of each
ticket on the `feat/` branch carry it.
