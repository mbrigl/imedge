# Ticket: An ADR decides how root gives files to the service user

## What to build

Three commands of the edge's program run as root and give what they write to the service user
`imedge`: `enroll`, the hub link's `csr`, `certificate`, and `trust`, and `migrate-php`. They do
so by two mechanisms in four files of `crates/imedge-node/src/`:

- `enrollment.rs` walks from `/` with no link followed and gives each file and directory on the
  way, through the descriptor it opened (`open_given`, `At`, `roots_and_empty`,
  `read_key_given`). `certificates.rs` takes that walk for the hub link's commands since ticket 04
  of backlog-defects-hygiene, and `main.rs` decides the owner (`owner_as`).
- `migrate_php.rs` gives what it wrote afterwards, by path, through
  `service_user::hand_over`, which opens each parent again.
- `no_follow.rs` and `service_user.rs` hold the pieces both use (`walk_visiting`,
  `owned_and_empty`, `ServiceUser::give`, `ServiceUser::may`).

No ADR decides how a command run as root gives files to the service user. The work met the cost
of that more than once:

- The first review of ticket 03 of backlog-defects-hygiene found a must-fix: a directory given
  away on the flag of the `mkdirat` that made a directory by that name. Its should-fix 2 found
  a `fchmod` on a directory that may have been swapped in.
- The first review of ticket 04 found a key given away before it was parsed as a key.
- The backlog entries `enroll-gives-a-directory-it-did-not-make`,
  `hub-link-csr-as-root-writes-a-key-the-node-cannot-read`, and
  `migration-opens-store-paths-as-root` each recorded a defect of this concept; the first two
  became tickets 03 and 04.
- The backlog entry `enroll-second-pass-does-not-check-write-access-again`, filed by
  backlog-defects-hygiene, records one more.

This ticket proposes an ADR through the `propose-adr` skill, its interrogation of the maintainer
included. The ADR decides:

- which commands give files to the service user;
- what they give: only what the walk made, or a directory of root's that is empty;
- that each give, change of mode, and read for that user decides on the descriptor the walk
  opened;
- what they refuse;
- whether the migration gives through the same walk, or why it keeps its own;
- how root is recognised. Ticket 04 of backlog-defects-hygiene left two comparisons:
  `read_key_given` compares with 0, and `roots_and_empty` with `geteuid()`. Decision 19 of that
  plan accepted only that the root clause of `read_key_given` stays untested, rather than a uid
  of root that a test could set. It did not decide that both comparisons stay. The ADR may unify
  them, within that decision.

Ticket 04 of this plan moves the code once the ADR is accepted. This ticket changes no code.

## Acceptance criteria

- [ ] Given the interrogation of the `propose-adr` skill, when the maintainer has answered, then a
      `proposed` ADR stands under `docs/adr/` with its index row, in commits of ADRs only, and
      the hand-off quotes the maintainer's answers that shaped it.
- [ ] Given the proposed ADR, when the maintainer has decided it, then it is accepted or rejected
      by them, and the hand-off names the decision. On a rejection, ticket 04 is deleted unworked
      in the same change, with the reason in its commit message.
- [ ] Given the ADR, when `scripts/check-docs.sh`, `scripts/check-adr-applies-paths.sh`, and
      `scripts/sensor-plain-rules.sh --require` run, then each passes.

## Read first

- Touches: `docs/adr/` (the new ADR and `README.md`).
- The code it decides on, read only: `crates/imedge-node/src/enrollment.rs`, `certificates.rs`,
  `migrate_php.rs`, `no_follow.rs`, `service_user.rs`, `main.rs`.
- [SEC-tokens-name-node-until-switch](../../adr/SEC-tokens-name-node-until-switch.md),
  [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md), and
  [API-node-renews-over-hub-link](../../adr/API-node-renews-over-hub-link.md): header, *Decision*,
  *Enforcement*.
- `docs/CONVENTIONS.md`: *Root decides on the descriptor it opened*, *A test of a defence builds
  the attack*, *A hook for tests stays out of the public API*.
- The hand-offs of tickets 03 and 04 of backlog-defects-hygiene, in the pull request of that plan
  (#23): why no test runs as real root.

## Blocked by

- None (can start immediately)

## Mode

with the human: the ticket takes a decision no ADR covers
([OPS-claude-code-human-merges §10](../../adr/OPS-claude-code-human-merges.md)), and the
maintainer decides ADRs
([OPS-claude-code-human-merges §12](../../adr/OPS-claude-code-human-merges.md)).
