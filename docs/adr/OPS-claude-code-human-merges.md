# OPS-claude-code-human-merges: Claude Code implements, a fresh session reviews, a human merges

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** every change and every session in this repository
- **Role:** harness

## Context

The migration is planned as tickets for coding agents
([`rust-migration`](../plan/rust-migration/spec.md)). The specification protects credentials,
the trust model of the mesh, and tenant isolation
([Threats & Forbidden Actions](../SPECIFICATION.md#threats--forbidden-actions)). The Dev Container
ships the Claude Code extension. One maintainer starts the project; more may join.

## Decision

We will let Claude Code implement tickets, review each change in a fresh session, and let a human
merge.

1. Claude Code implements a ticket in its own session.
2. A fresh Claude Code session reviews each change by the `review` skill before hand-off.
3. A human reads every pull request and merges it.
4. The plan lies in the tree under `docs/plan/`.
5. At most two tickets may be open in agent work at once.
6. No ticket runs unattended that touches peer links, certificates, credentials, tenant isolation,
   the compatibility contract, or data migration.
7. The maintainer decides ADRs and changes to the specification.

**Out of scope:** which model version each session uses, and parallel sessions beyond two tickets.

## Latitude

- The plan form, tree or issues:
  [backlog entry](../../.agents/skills/propose-adr/concepts/backlog.md).
- The cap on open agent work, raised by a new ADR once review keeps up.

## Alternatives considered

- **Parallel tickets under a higher cap** — review of migration slices against the PHP behaviour is
  the bottleneck; more open work produces a review backlog.
- **Plan in GitHub issues** — the tickets carry acceptance criteria that reviewers read with the
  code; the tree keeps them together.

## Sources / Prior art

- [Harness catalogue entry](../../.agents/skills/propose-adr/concepts/harness.md)

## Consequences

- Positive: every change is read by a human before it reaches `main`.
- Negative / trade-offs: throughput is bound by one reviewer.
- Follow-ups: a second maintainer and code owners per part of the system.

## Enforcement

**Not mechanically decidable:** who reviews and what runs unattended is a matter of process. The
branch rules of `main` and the review step of the pull request template carry it.
