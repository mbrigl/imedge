# Ticket: Root gives files to the service user by one walk that an ADR decides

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
- The two meanings of root of ticket 04 (`read_key_given` compares with 0, `roots_and_empty` with
  `geteuid()`) stand by decision 19 of that plan; this ticket does not reopen that decision. It
  states it in the ADR.

The convention *Root decides on the descriptor it opened* of `docs/CONVENTIONS.md`, added by the
design revision of 2026-12-12, holds the lesson as prose. This ticket proposes an ADR through the
`propose-adr` skill that decides the walk: which commands give, what they give (only what the
walk made, or a directory of root's that is empty), on which descriptor they decide, and what
they refuse. Once the maintainer accepts it, the session moves the walk into one module that the
three commands share, and `hand_over` gives through it, or the ADR says why the migration keeps
its own.

## Acceptance criteria

- [ ] Given the proposed ADR, when the maintainer has decided it, then it is accepted or rejected
      by them, and its *Enforcement* names the tests that cite it.
- [ ] Given the accepted ADR, when the walk has moved, then one module of `crates/imedge-node/src/`
      holds the give, and `enrollment.rs`, `certificates.rs`, and `migrate_php.rs` call it; the
      hand-off names each function that moved or went.
- [ ] Given the tests of the enrollment, of the hub link certificates, and of the migration, when
      the move lands, then each passes unchanged, or the hand-off names the reason for each one
      that changed.
- [ ] Given a mutant that gives a directory on a name instead of the opened descriptor, when the
      tests run, then one of them fails; the hand-off names the mutant and the test.

## Read first

- Touches: `crates/imedge-node/src/enrollment.rs`, `certificates.rs`, `migrate_php.rs`,
  `no_follow.rs`, `service_user.rs`, `main.rs`, their tests `crates/imedge-node/tests/` and
  `crates/imedge-hub/tests/enrollment.rs`, and `docs/ARCHITECTURE.md` (the node's composition).
- [SEC-enrollment-on-hub-link-port](../../adr/SEC-enrollment-on-hub-link-port.md),
  [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md), and
  [API-node-renews-over-hub-link](../../adr/API-node-renews-over-hub-link.md): header, *Decision*,
  *Enforcement*.
- `docs/CONVENTIONS.md`: *Root decides on the descriptor it opened*, *A test of a defence builds
  the attack*.
- The hand-offs of tickets 03 and 04 of backlog-defects-hygiene, in the pull request of that plan
  (#23): why no test runs as real root.

## Blocked by

- None (can start immediately)

## Mode

with the human: the ticket needs a decision no ADR covers
([OPS-claude-code-human-merges §10](../../adr/OPS-claude-code-human-merges.md)), and the
maintainer decides ADRs
([OPS-claude-code-human-merges §12](../../adr/OPS-claude-code-human-merges.md)). The move after
the acceptance touches node keys and certificates, so its review checks it against the threats of
the specification ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)).
