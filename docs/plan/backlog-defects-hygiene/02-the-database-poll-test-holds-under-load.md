# Ticket: The test of the edge nodes polling from the database holds under load

## What to build

On 2026-12-10 a run of the full check on a change that touched no Rust file failed
`the_edge_nodes_poll_their_targets_from_the_database_and_keep_no_secret` of
`crates/imedge-hub/tests/mysql_configuration.rs` (feature `mysql`) with "target …7a01 is not
reachable after 90s". The log of edge node `edge-a` said "the poll of slot 7 still runs". The
next run on the same tree, twenty minutes later, passed; other sessions ran `cargo` at the time.
This ticket takes up the backlog entry `mysql-configuration-poll-test-target-not-reachable`,
which the commit that filed it deleted.

By the maintainer's decision of 2026-12-11 the session fixes it by reasoning. It finds the race
by reading the test, its wait `reachable`, and the edge node's polling of targets in slots, and by
a stress run under load. It answers what the entry left open: whether a poll that hangs holds its
slot past the test's 90 s, or whether the test waits on the clock where an event of the node's
would order it. The test then orders by events, not the clock; a bound stays only as the guard
against a hang. Its failure message tells the cases apart: no poll started, a poll still running,
the poll failed, or the health not yet in the database. Where the race lies in the polling, the
fix comes with a test of its own.

The stress run: the test alone (`cargo test -p imedge-hub --features mysql --test
mysql_configuration`), twenty times in a row, while twice as many busy loops as processors run
(`nproc`). The hand-off and the commit name the run and its result.

## Acceptance criteria

- [ ] Given the test fails, when the target is not reachable, then the message names which of
      the cases above holds, besides the nodes' logs.
- [ ] Given the race, when the session has found it, then the hand-off names it with the reading
      or the run that shows it, before any fix.
- [ ] Given the stress run under load, when it runs on the fixed tree, then all twenty runs pass.
- [ ] Given the test, when it is read, then it waits on events of the node or the database, and
      on no elapsed time but a guard against a hang.

## Read first

- Touches: `crates/imedge-hub/tests/mysql_configuration.rs` (`health`, `reachable`, the test at
  line 393), `crates/imedge-hub/tests/common/processes.rs` (`EdgeNode`, `Agent`); where the race
  lies in the polling, `crates/imedge-app/src/collect.rs` (the slots).
- [DAT-mysql-mode-ends-with-rest](../../adr/DAT-mysql-mode-ends-with-rest.md),
  [API-hub-link-drops-deleted-nodes](../../adr/API-hub-link-drops-deleted-nodes.md).
- `docs/CONVENTIONS.md`: *A test orders by events, not by the clock*.
- The seam: the hub and the edge nodes as processes, MariaDB and snmpsim as the test starts them.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The stress run and the test itself decide the criteria.
- The scope is one test, its helpers, and, where the race lies there, the polling of slots; a
  wrong result costs one revert.
- It touches the shipping of credentials only as the test reads it, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification (clause 9). It fits
  under the cap of clause 6.
- A wrong result shows as the test red again under load, or as a polling test red in CI; the
  revert undoes it.
- Stop: after three stress runs that fail on fixes the session reasoned out, or when MariaDB or
  snmpsim cannot run here, the session hands off with its findings.
