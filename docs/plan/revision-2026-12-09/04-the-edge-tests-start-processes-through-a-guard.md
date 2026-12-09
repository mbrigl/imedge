# Ticket: The edge node's tests start their processes through a guard, and a check holds them to it

## What to build

A child that another thread of a test process forks holds a copy of every descriptor until it runs
its program. Ticket 01 of this revision closed that window for the hub's tests: they start every
process through the mutex `FORKS` of `crates/imedge-hub/tests/common/mod.rs`, and the test
`crates/imedge-hub/tests/forks.rs` fails on a start past it.

The edge node's tests have the same exposure and no guard. Ticket 01's session reported it
(hand-off of pull request for revision-2026-12-09, tickets 01–03):

- `crates/imedge-node/tests/follow_and_accept.rs` opens `state.redb` in the test process, drops it,
  then starts `imedge run` on the same file, while the other tests of that binary start processes
  at the same time;
- redb locks its file so that a forked child keeps the lock until it runs its program, as the
  hub's inventory lock did, so the node there can be refused with "database already open" under
  load.

The build job of pull request #7 failed once with ETXTBSY from the same mechanism (4ba2334f), in
the adapters' tests.

This ticket gives the tests of `crates/imedge-node/tests/` a guard of their own, in the shape of
the hub's (`spawn`, `runs`, `output`, a `Running`-like start), routes every process start of those
tests through it, and extends the check of ticket 01 to `crates/imedge-node/tests/`, or adds its
twin there. The session says in the hand-off which, and why. Whether the adapter crates' tests
need the same is the session's finding to report, not to build.

## Acceptance criteria

- [ ] Given the tests of `crates/imedge-node/tests/`, when the check runs, then it passes, and no
      test starts a process other than through the functions of the edge's guard.
- [ ] Given a test file of `crates/imedge-node/tests/` with a `Command::new(..).spawn()`,
      `.status()`, or `.output()` outside the guard, a builder chain over several lines included,
      when the check runs, then it fails and names the file and the line.
- [ ] Given a call through the guard's functions, or a comment or a string that holds `.spawn()`,
      when the check runs, then it passes.
- [ ] Given `follow_and_accept.rs`, when the node is started on the store the test dropped, then
      that start goes through the guard.
- [ ] Given `scripts/check-all.sh`, when it runs, then it runs the check.

## Read first

- Touches: `crates/imedge-node/tests/*.rs`, a shared module of them, and the check of ticket 01
  (`crates/imedge-hub/tests/forks.rs`) or its twin with its table.
- `docs/CONVENTIONS.md`: *A test process forks while it holds nothing a child keeps*, *A check's
  cases are a table*.
- Ticket 01's commits on this branch and the doc comment of `FORKS`.

## Blocked by

- None (can start immediately); ticket 01 of this revision, whose guard and check it copies,
  has landed on this branch.

## Mode

unattended:

- Tests decide every criterion, the check's cases among them.
- The scope is the edge node's tests and one check; a wrong result costs one revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) keeps with the
  human, and fits under the cap of
  [OPS-claude-code-human-merges §6](../../adr/OPS-claude-code-human-merges.md).
- Stop: when the guard slows `cargo test -p imedge-node` by more than 20 % against the base, the
  session hands off with both times instead of trying on.
