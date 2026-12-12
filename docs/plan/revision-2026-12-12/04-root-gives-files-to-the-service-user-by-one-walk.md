# Ticket: Root gives files to the service user by one walk

## What to build

Ticket 03 of this plan proposes the ADR that decides how a command run as root gives files to the
service user `imedge`. Once the maintainer accepts it, this ticket moves the code to that
decision. One module of `crates/imedge-node/src/` holds the walk that gives. The commands
`enroll`, `csr`, `certificate`, and `trust` with `--hub-link`, and `migrate-php` call it, or the
migration keeps its own as the ADR says. Today the give is spread over `enrollment.rs`,
`certificates.rs`, `migrate_php.rs` (`service_user::hand_over`), `no_follow.rs`,
`service_user.rs`, and `main.rs`; ticket 03 names the functions.

Ticket 03 closes once the maintainer has decided its ADR. Where the maintainer rejects the ADR,
this ticket is deleted unworked, in the change that records the rejection.

The convention *Root decides on the descriptor it opened* of `docs/CONVENTIONS.md` states the
lesson that the ADR then decides. In the same change, the session replaces the entry by a link to
the ADR, or deletes it where the ADR's *Enforcement* names the same review point, so that the
rule stands in one place.

## Acceptance criteria

- [ ] Given the accepted ADR, when the move lands, then one module of `crates/imedge-node/src/`
      holds the give, and the commands call it as the ADR decides; the hand-off names each
      function that moved or went.
- [ ] Given the tests of the enrollment, of the hub link certificates, and of the migration, when
      the move lands, then each passes unchanged, or the hand-off names the reason for each one
      that changed.
- [ ] Given each test the ADR's *Enforcement* names, when it runs, then it cites the ADR with a
      `Verifies:` marker and passes.
- [ ] Given the moved code, when the review reads it, then each give, change of mode, and read
      for the service user goes through the descriptor the walk opened. This is a review point,
      not a test. A test of it has to swap an entry between the open and the give, and that
      needs a hook inside the path root runs. Decision 19 of backlog-defects-hygiene refused such
      a widening of a security path for tests alone. The session adds no such hook, unless the
      ADR decides one.
- [ ] Given `docs/CONVENTIONS.md`, when the move lands, then *Root decides on the descriptor it
      opened* is a link to the ADR or gone, and no other document states the rule a second time.

## Read first

- Touches: `crates/imedge-node/src/enrollment.rs`, `certificates.rs`, `migrate_php.rs`,
  `no_follow.rs`, `service_user.rs`, `main.rs`, their tests under `crates/imedge-node/tests/` and
  `crates/imedge-hub/tests/enrollment.rs`, `docs/CONVENTIONS.md`, and `docs/ARCHITECTURE.md`
  (the node's composition).
- The ADR that ticket 03 proposes: in full.
- [SEC-tokens-name-node-until-switch](../../adr/SEC-tokens-name-node-until-switch.md),
  [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md), and
  [API-node-renews-over-hub-link](../../adr/API-node-renews-over-hub-link.md): header, *Decision*,
  *Enforcement*.
- `docs/CONVENTIONS.md`: *A rule changes everywhere it is stated*, *A test of a defence builds the
  attack*, *A hook for tests stays out of the public API*.

## Blocked by

- docs/plan/revision-2026-12-12/03-an-adr-decides-how-root-gives-files-to-the-service-user.md

## Mode

with the human: the move touches node keys and certificates, and the commands run as root. Its
review checks it against the threats of the specification
([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)). The maintainer
may switch it to unattended once the ADR is accepted, by answering here the conditions of
[`AGENTS.md` §4](../../../AGENTS.md#4-working-style). The stop: where the ADR leaves a choice of
the move open, the session hands off.
