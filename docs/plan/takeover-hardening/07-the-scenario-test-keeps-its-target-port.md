# Ticket: The scenario test keeps the port of its target for the whole test

## What to build

`an_edge_node_reports_a_target_that_starts_answering` of `crates/imedge-node/tests/scenarios.rs`
binds `127.0.0.1:0`, drops the listener at once, and keeps the port number as the target of a TCP
scenario. Ten seconds later it binds that port again with `TcpListener::bind(target).unwrap()`.
Another process may take the freed port in between. Then the test panics with `AddrInUse`, or the
node's first probe finds that other process listening and the test fails with "no event within
30 s". The test runs once per role build in `scripts/check-build.sh`. The tests of
`crates/imedge-adapter-tcp/src/lib.rs` take a "closed" port the same way
(`a_target_that_does_not_connect_answered_none`, `the_limit_holds_across_polls`). Verified at
4202ab3f.

After this ticket, each of these tests holds its port from the start to its end. The target
refuses a connection while the test wants it refused, and accepts one once the test wants it to
answer, on the same socket. A socket that is bound but not listening refuses a connection on Linux
and keeps the port; `listen` on it later makes it answer. The session chooses the means, such as a
crate the workspace already has, and says why in the hand-off.

## Acceptance criteria

- [ ] Given the scenario test, when it runs, then no other process can take the target's port
      between the node's first probe and the bind that makes the target answer.
- [ ] Given the scenario test, when the node probes the target first, then the probe finds it
      refused, and once the test makes it answer, the node logs the change from 0 to 1 within the
      deadline, as before.
- [ ] Given the tests of the TCP adapter that need a refused port, when they run, then each holds
      its port for the whole test and still finds it refused.
- [ ] Given a freed-port bind that remains in the tests of these two crates, when the session
      searches for `bind("127.0.0.1:0")` followed by a drop, then none is left, or the hand-off
      names each that stays and why.

## Read first

- Touches: `crates/imedge-node/tests/scenarios.rs`, `crates/imedge-adapter-tcp/src/lib.rs`, and
  `Cargo.toml` of a crate whose tests need a dev-dependency.
- `docs/CONVENTIONS.md`: *A test orders by events, not by the clock*.
- [OPS-crates-chosen-per-port](../../adr/OPS-crates-chosen-per-port.md) and
  [SEC-no-system-libraries](../../adr/SEC-no-system-libraries.md), *Decision*, where a
  dev-dependency is added.
- Seam: the two tests themselves.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The tests decide every criterion; the search of the last criterion is a command.
- The scope is three tests; a wrong result costs one revert.
- It touches nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) names. It fits
  under the cap of [OPS-claude-code-human-merges §6](../../adr/OPS-claude-code-human-merges.md).
- A wrong result shows as a red or flaky test of the two crates; the revert undoes it.
- Stop: when holding the port needs a new dependency that compiles C code or a change to
  `deny.toml`, the session hands off instead.
