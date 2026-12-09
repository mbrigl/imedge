# Ticket: The hub's tests start their processes through the guard, and a check holds them to it

## What to build

A child that another thread of a test process forks holds a copy of every descriptor until it runs
its program. The central inventory of the hub locks its database by a `flock` on such a
descriptor. So a store that a test drops in that window stays locked, and a hub started then
refuses with "another hub holds the database … inventory.lock is locked". The build job of pull
request #12 failed so in `crates/imedge-hub/tests/compare.rs` (fixed in 018c717f). The fix routed
that file's processes through the mutex `FORKS` of `crates/imedge-hub/tests/common/mod.rs`
(`spawn`, `runs`, `output`, `Running::start`). It also gave `Hub::inventory` five seconds of
retries for the processes that another crate's helper forks outside the guard. The build job of
pull request #7 failed once with ETXTBSY from the same mechanism (4ba2334f).

The other test files of the hub still start processes directly. A grep of `.spawn()`,
`.status()`, and `.output()` outside `common/mod.rs` finds 23 calls in 11 files, among them
`local_socket.rs`, `switch.rs`, and `common/processes.rs`. The grep is a heuristic. Two of its
calls, `store.rs:70` and `:175`, call a local `fn spawn(&self)` that already goes through
`Running::start`, so they bypass nothing. The real bypasses are builder chains that span several
lines. Each can fork while another test of the binary holds the inventory open. Nothing stops the
next test from adding one more.

This ticket routes every process a test of `imedge-hub` starts through the guard. It adds a
check that fails on a process start in `crates/imedge-hub/tests/` that bypasses the guard. The
check may be a test of the hub crate that reads its test sources, as the structural test
`crates/imedge-node/tests/architecture.rs` reads the code. It may also be a rule of a bash check
with its cases in a table (convention *A check's cases are a table*). The session chooses and
says why in the hand-off. Whether the edge's tests need the same guard is the session's finding
to report, not to build.

Out of scope: the MariaDB server that `imedge_adapter_php_mysql::testing` starts forks outside the
guard, in another crate's code, and a check of `crates/imedge-hub/tests/` cannot see it. The
five-second retry of `Hub::inventory` stays for it, as a guard against a hang. The hand-off names
both.

## Acceptance criteria

- [ ] Given the tests of `crates/imedge-hub/tests/`, when the check runs, then it passes, and no
      test starts a process other than through the functions of the guard in `common/mod.rs`.
- [ ] Given a test file with a `Command::new(..).spawn()`, `.status()`, or `.output()` outside the
      guard, when the check runs, then it fails and names the file and the line.
- [ ] Given a call through `spawn`, `runs`, `output`, or `Running::start`, when the check runs,
      then it passes; a comment or a string that holds `.spawn()` does not fail it.
- [ ] Given a `Command` builder chain that spans several lines and ends in `.spawn()`,
      `.status()`, or `.output()` outside the guard, when the check runs, then it fails and names
      the file and the line.
- [ ] Given a local method of a test file named `spawn` that routes through `Running::start`, as
      `store.rs` has, when the check runs, then it passes; the same method that calls
      `Command::spawn` directly fails it.
- [ ] Given `scripts/check-all.sh`, when it runs, then it runs the check.

## Read first

- Touches: `crates/imedge-hub/tests/common/mod.rs`, `crates/imedge-hub/tests/common/processes.rs`,
  `crates/imedge-hub/tests/*.rs`, and the check's own file and table.
- `docs/CONVENTIONS.md`: *A test process forks while it holds nothing a child keeps*, *A test
  orders by events, not by the clock*, *A check's cases are a table*.
- Commits 018c717f and 4ba2334f, and the doc comments of `FORKS` and `Hub::inventory`.
- [ARC-composition-roots-only-wire §9](../../adr/ARC-composition-roots-only-wire.md): the
  composition crate starts processes only in its tests.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Tests decide every criterion, the check's cases among them.
- The scope is the hub's tests and one check; a wrong result costs one revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) keeps with the
  human. It fits under the cap of
  [OPS-claude-code-human-merges §6](../../adr/OPS-claude-code-human-merges.md).
- A wrong result shows as a red check-all or a flaky hub test in CI; the revert undoes it.
- Stop: when the guard serialises the hub's tests so far that `cargo test -p imedge-hub` runs more
  than 20 % slower than at the base, the session hands off with both times instead of trying on.
