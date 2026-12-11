# Ticket: The test of a failed renewal holds under load

## What to build

On 2026-12-10 the pre-push run of the full check failed
`a_failed_renewal_keeps_the_files_and_the_node_renews_again_later` of
`crates/imedge-node/tests/renewal.rs` with "a renewal, not None" at `renewal`, while two other
sessions ran `cargo`; run alone five times right after, it passed in 36 to 39 s each. `next`
returns `None` in three cases: the stream ended, a read failed (`Some(Err(_))`, such as a TLS
error or a frame over the codec's limit), or a frame carried a kind `decode` does not know. The
message tells them apart no more than it names the link it happened on. This ticket takes up the
backlog entry `renewal-test-link-ends-before-the-request`, which the commit that filed it
deleted.

By the maintainer's decision of 2026-12-11 the session fixes it by reasoning. It finds the race
by reading the test and the node's renewal over the hub link, and by a stress run under load. It
answers what the entry left open: which of the three cases it was and on which link, and whether
the node ends a link whose hello or welcome comes late, or retries the renewal on a timer whose
order the test assumes. The test then orders by events, not the clock. Where the race lies in the
node, the node's fix comes with a test of its own.

The stress run: the test alone, twenty times in a row, while twice as many busy loops as
processors run (`nproc`). The hand-off and the commit name the run and its result.

## Acceptance criteria

- [ ] Given the test fails, when `next` ends a link, then the message names the case (end of
      stream, the read's error, or the unknown kind) and the link of the test it happened on.
- [ ] Given the race, when the session has found it, then the hand-off names it with the reading
      or the run that shows it, before any fix.
- [ ] Given the stress run under load, when it runs on the fixed tree, then all twenty runs pass.
- [ ] Given the test, when it is read, then it waits on no sleep and no elapsed time but the
      guard of `within` against a hang.

## Read first

- Touches: `crates/imedge-node/tests/renewal.rs` (`within`, `next`, `renewal`, the test at line
  385); where the race lies in the node, `crates/imedge-node/src/renewal.rs` and
  `crates/imedge-node/src/hub_link.rs`.
- [API-node-renews-over-hub-link](../../adr/API-node-renews-over-hub-link.md),
  [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md).
- `docs/CONVENTIONS.md`: *A test orders by events, not by the clock*.
- The seam: the test's own fake hub over the hub link.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The stress run and the test itself decide the criteria.
- The scope is one test and, where the race lies there, the node's renewal; a wrong result costs
  one revert.
- It touches the hub link and certificates, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification (clause 9). It fits
  under the cap of clause 6.
- A wrong result shows as the test red again under load, or as a renewal test red in CI; the
  revert undoes it.
- Stop: after three stress runs that fail on fixes the session reasoned out, or when the fix
  needs a change of the hub link's protocol, the session hands off with its findings.
