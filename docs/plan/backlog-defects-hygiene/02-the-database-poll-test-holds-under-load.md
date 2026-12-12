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
(`nproc`). The hand-off and the commit name the run on the unfixed tree first, then on the fixed
one. Ticket 01 found that busy loops passed twenty times on its unfixed tree too: a stall in its
test's hub reproduced the failure. Where the busy loops do not reproduce this failure, the session
injects a stall or delay at the step it suspects, such as a poll that hangs past its slot or a
change stream that delivers late. That injection is the evidence: it reproduces the failure on the
unfixed tree, and the fixed test passes with it. The hand-off names the injection and how to run
it; it is not kept in the tree unless a test of its own holds it.

## Acceptance criteria

- [ ] Given the injected stall or delay on the unfixed tree, when the test fails, then the
      message names which of the cases above holds, besides the nodes' logs; the hand-off quotes
      it.
- [ ] Given the race, when the session has found it, then the hand-off names it with the reading
      or the run that shows it, before any fix.
- [ ] Given the stress run under load, when it runs on the unfixed tree, then the hand-off states
      how many of the twenty runs passed.
- [ ] Given the stress run under load, when it runs on the fixed tree, then all twenty runs pass,
      and the test passes with the injected stall or delay where the session needed one.
- [ ] Given the test, when it is read, then it waits on events of the node or the database, and
      on no elapsed time but a guard against a hang.

## Read first

- Touches: `crates/imedge-hub/tests/mysql_configuration.rs` (`health`, `reachable`, the test at
  line 393), `crates/imedge-hub/tests/common/processes.rs` (`EdgeNode`, `Agent`); where the race
  lies in the polling, `crates/imedge-app/src/collect.rs` (the slots).
- [DAT-mysql-mode-ends-with-rest](../../adr/DAT-mysql-mode-ends-with-rest.md),
  [API-hub-link-drops-deleted-nodes](../../adr/API-hub-link-drops-deleted-nodes.md).
- `docs/CONVENTIONS.md`: *A test orders by events, not by the clock*.
- The seam: the hub and the edge nodes as processes, MariaDB and snmpsim as the test starts them;
  for the failure message, the injected stall or delay.
- The golden path: ticket 01's fix of the renewal test (commits a7e689e0 and 1018204f), which named
  the case of the failure and reproduced it with a stall.

## Blocked by

- docs/plan/backlog-defects-hygiene/11-the-snmp-adapter-shares-no-port.md

## Mode

unattended:

- The stress run, the injected stall or delay, and the test itself decide the criteria; the
  review reads criterion 5.
- The scope is one test, its helpers, and, where the race lies there, the polling of slots; a
  wrong result costs one revert.
- It touches the shipping of credentials only as the test reads it, which
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) lets run
  unattended; its review checks it against the threats of the specification (clause 9). It fits
  under the cap of clause 6.
- A wrong result shows as the test red again under load, or as a polling test red in CI; the
  revert undoes it.
- Stop: the session hands off with its findings after three stress runs that fail on fixes it
  reasoned out, when MariaDB or snmpsim cannot run here, or when after two hours neither the busy
  loops nor an injected stall or delay reproduce the failure.

## Where it stands (2026-12-12, after review 1)

Landed on the branch: d7f1e3d4 (the message names the case), 102339ec (the wait orders by events
and waits out a stall of the agent), 26fa1152 (review 1: a committed test pins that wait, the
case "a poll still runs" reads the target's own slot, one stall counted per failing). They stay:
they made the race below visible and name it. The ticket is not done; the race lies in the
polling, and its fix needs a decision.

**The race.** The SNMP adapter's client sockets (`imedge-adapter-snmp`, `bind()` through
`UdpTransport::bind("[::]:0")` of async-snmp) are bound with `SO_REUSEADDR`: async-snmp sets it
on every client socket (`vendor/async-snmp/src/transport/udp.rs`, `bind_udp_socket(..., true)`;
its own comment says it "allows another process to bind the same port and steal traffic"). On
Linux an ephemeral bind of a socket with `SO_REUSEADDR` can be handed a port another such socket
holds, and the later socket then receives every datagram to that port. Measured here: of 3000
such binds 135 ports were handed out twice; of two sockets on one port, the second received 4 of 4
datagrams, the first none. An edge node binds one socket per core (16 here); several edge nodes
of parallel tests (check-all runs the test binaries side by side) make a shared port likely. The
node whose port is taken sends its requests, the agent answers them, and the answers go to the
other process: each poll times out after 10 s, the node logs "the poll of slot N still runs",
holds the target failing, and never recovers while the other socket lives. That is the log of
2026-12-10.

**The runs that show it.**
- The stress run after review 1 (the test file alone, 20 times under 32 busy loops, at 61761ebd
  plus the review fixes): 19 passed, run 18 failed after 97 s with "the target …7a01 is not
  reachable 90s after the wait began: the poll failed: the node holds the target failing, its
  last poll got no answer", edge-a's log "the poll of slot 7 still runs", edge-b polling on (11
  polls). The agent's log (`/tmp/imedge-hub-agent-3598144/agent/log`) holds edge-a's requests
  from its port 47909 every 5 s, each answered at once; the node retried each, so no answer
  reached it, while the test's own snmpget was answered (the stall branch was not taken). The new
  fourth test, running beside it, started another edge node with 16 such sockets at that time.
- The injection: `steal.py <seconds>` (scratchpad of the session, below) binds a dual-stack UDP
  socket with `SO_REUSEADDR` on each UDP port of the test's edge-a once it runs. The test then
  fails with "the target …7a04 is not reachable 90s after the wait began: the poll failed: …",
  the log saying "the poll of slot 7 still runs" and "the poll of slot 18 still runs".
- The earlier answer of this ticket (a stall of the agent) stays possible, but it does not
  explain a target failing for 90 s while the agent answers; this does.

**Why the session stops.** The fix is a client socket without `SO_REUSEADDR`, which async-snmp
offers no option for. Its copy under `vendor/async-snmp/` may differ from the release only in the
DES padding limit; any other change needs a new ADR (OPS-async-snmp-patched-locally §3, §5). The
choices for the maintainer: a new ADR that lets the copy bind client sockets without
`SO_REUSEADDR` (and an upstream report); or an adapter that brings its own socket, which async-snmp
0.18 does not accept for `UdpHandle`. The test of its own then: two sockets of the adapter
cannot be handed the port of another `SO_REUSEADDR` socket, or a node whose port another socket
binds still gets its answers.

**The decision.** The maintainer decided on 2026-12-12 for the first choice: the proposed
[OPS-snmp-client-sockets-without-reuseaddr](../../adr/OPS-snmp-client-sockets-without-reuseaddr.md)
and ticket 11, which builds the patch and its test. This ticket resumes once ticket 11 lands. The
session that resumes it runs the stress run of the test file again under parallel load, with the
injection `steal.py`, and finishes the hand-off.

The scripts (not in the tree): `stall.sh` and `steal.py` under
`/tmp/claude-1000/s/146609348032/scratchpad/t02/`; the hand-off draft is
`.scratch/backlog-defects-hygiene-02.md` of the worktree.
