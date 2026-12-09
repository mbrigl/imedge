# Ticket: The test of the passed-on answers holds its bound with small answers

## What to build

`answers_passed_back_to_a_slow_hub_are_refused_beyond_their_bound_and_the_link_stays` of
`crates/imedge-adapter-php-hub/tests/links.rs` has the peer answer three relayed requests with
three eighths of `QUEUED_AT_MOST` each, 24 MiB, and holds two of them in the queue of the hub link.
Each answer lives at once as the peer's string, its JSON, its frame, and the node's read and
queued copies. So the test peaks at about 250 MB and takes about 6 s in a debug build. On a small
CI runner, or beside the other tests of the crate, it may run short of memory. The share is the
constant `PASSED_ON_ANSWERS_QUEUED_AT_MOST` of `crates/imedge-adapter-php-hub/src/link.rs`, equal
to `QUEUED_AT_MOST`, so no test can choose a smaller one. Verified at 4202ab3f.

After this ticket, the share of passed-on answers is a setting of a link, whose default is
`PASSED_ON_ANSWERS_QUEUED_AT_MOST`, and only the composition and the tests set it. The test sets a
share of, for example, 1 MiB and answers with three eighths of it, so that two answers fit and a
third does not, as before. A unit test holds that a link the composition builds uses the default.

## Acceptance criteria

- [ ] Given a link of a share of 1 MiB, when the peer answers three relayed requests with three
      eighths of the share each while the hub reads nothing, then two answers wait for the hub,
      the third is replaced by a refusal with `PASSING_ON_BUSY`, and the link stays.
- [ ] Given the test, when it runs in a debug build, then it allocates no answer above 1 MiB.
- [ ] Given a link built by the node's composition, when it starts, then its share of passed-on
      answers is `PASSED_ON_ANSWERS_QUEUED_AT_MOST`.
- [ ] Given the other tests of the link's bounds, when they run, then they pass unchanged.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/link.rs`,
  `crates/imedge-adapter-php-hub/tests/links.rs`, and `crates/imedge-node/src/peer_links.rs`,
  which builds the peer links.
- [ARC-php-schema-in-shared-crate](../../adr/ARC-php-schema-in-shared-crate.md) and
  [ARC-composition-roots-only-wire](../../adr/ARC-composition-roots-only-wire.md), *Decision*;
  Q-6 of the specification.
- Seam: the link tests of the PHP-hub adapter.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Tests decide every criterion.
- The scope is one setting of a link and one test; a wrong result costs one revert.
- It touches the bounds of a peer link, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)). It shares
  `link.rs` with ticket 06, so the two must not be open at once
  ([OPS-claude-code-human-merges §7](../../adr/OPS-claude-code-human-merges.md)).
- A wrong result shows as a red link test; the revert undoes it.
- Stop: when the setting would reach an operator's configuration, or any production path could set
  a share other than the default, the session hands off.
