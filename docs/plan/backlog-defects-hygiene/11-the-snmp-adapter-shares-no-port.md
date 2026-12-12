# Ticket: No other socket takes a port of the SNMP adapter

## What to build

Ticket 02 stopped at a race in the SNMP adapter's client sockets. async-snmp 0.18.1 binds each of
them with `SO_REUSEADDR`. On Linux an ephemeral bind with that option may be handed a port another
such socket holds, and the later socket then receives every answer to that port. An edge node
whose port is taken sends its polls, the agent answers them, and the answers reach the other
process: the node holds the target failing while that socket lives. The section *Where it
stands* of ticket 02 holds the runs that show it.

By the maintainer's decision of 2026-12-12 the vendored copy binds its client sockets without
`SO_REUSEADDR`, as
[OPS-snmp-client-sockets-without-reuseaddr](../../adr/OPS-snmp-client-sockets-without-reuseaddr.md)
decides once the maintainer accepts it. The session builds that patch and its test, and records
the patch where the vendored copy's record asks.

- `UdpTransportBuilder::build` in `vendor/async-snmp/src/transport/udp.rs` binds without
  `SO_REUSEADDR`. That covers the adapter's client sockets and the agent's sender of
  notifications (`src/agent/notification.rs`), which binds through `UdpTransport::bind`. The
  listening sockets of the agent and the notification receiver stay as they are.
- The change carries the comment `Local patch of imedge-rs`, which names the reason and the
  draft of the upstream report, as the other two changes do. The comment in `bind_udp_socket` of
  `src/util.rs` that names client sockets as the place for the option says that this copy binds
  none with it.
- `vendor/NOTICE.md` names the third change, its test, and when it goes.
- The new test at the adapter's seam fails without the patch and passes with it.

The draft of the upstream report stands in `.scratch/upstream-async-snmp-so-reuseaddr.md` of the
main checkout, outside the tree. The session moves it beside the first one, as
`vendor/async-snmp-upstream-issue-so-reuseaddr.md`, where the comment and `vendor/NOTICE.md` can
name it. Where the maintainer has sent it by then, they name the upstream issue instead. Where the
draft is gone, the session writes it anew from the ADR's *Context* and *Sources*: a title, what
was observed, what was measured, a reproduction, and the proposed fix, with no name, path, or
data of this project. The maintainer decides whether and when to send it.

## Acceptance criteria

- [ ] Given an open SNMP adapter, when a dual-stack UDP socket with `SO_REUSEADDR`, and one with
      `SO_REUSEADDR` and `SO_REUSEPORT`, bind the port of each of the adapter's client sockets,
      then every such bind fails with `EADDRINUSE`, and a get through the adapter is answered by
      the stand-in agent.
- [ ] Given the copy without the patch, when the same test runs, then it fails; the hand-off
      quotes the failure.
- [ ] Given the copy, when it is compared with the package async-snmp 0.18.1, then it differs only
      in the three local changes, each marked `Local patch of imedge-rs`; the hand-off names the
      command of the comparison.
- [ ] Given `vendor/NOTICE.md`, when it is read, then it names three changes, the test of each,
      and when each goes.
- [ ] Given the change, when the full check runs, then the tests of `imedge-adapter-snmp` and the
      hub's tests that start edge nodes pass, and the traceability check finds the new test's
      marker `Verifies: OPS-snmp-client-sockets-without-reuseaddr`. The test is
      `no_other_socket_takes_a_port_of_the_adapter_and_a_get_through_it_is_answered`, as the
      ADR's *Enforcement* names it.

## Read first

- Touches: `vendor/async-snmp/src/transport/udp.rs` (`UdpTransportBuilder::build`),
  `vendor/async-snmp/src/util.rs` (the comment of `bind_udp_socket`), `vendor/NOTICE.md`,
  `vendor/async-snmp-upstream-issue-so-reuseaddr.md` (new),
  `crates/imedge-adapter-snmp/tests/sockets.rs` (new).
- The ADRs:
  [OPS-snmp-client-sockets-without-reuseaddr](../../adr/OPS-snmp-client-sockets-without-reuseaddr.md),
  [OPS-async-snmp-patched-locally](../../adr/OPS-async-snmp-patched-locally.md) (clauses 2 to 4),
  [OPS-trap-port-by-socket-activation](../../adr/OPS-trap-port-by-socket-activation.md) (clause 5,
  the second change, whose form this one copies).
- The section *Where it stands* of
  `docs/plan/backlog-defects-hygiene/02-the-database-poll-test-holds-under-load.md`.
- The golden path: the second local change, its comments in
  `vendor/async-snmp/src/notification/mod.rs`, and its entry in `vendor/NOTICE.md`.
- The seam: the adapter as `crates/imedge-adapter-snmp/tests/des_padding.rs` opens it, by
  `collector` of `tests/common/mod.rs`, with the in-process agent of `tests/common/agent.rs`. The
  test learns the ports of the adapter's sockets without a public function for tests alone (ticket
  08), for example from the UDP sockets of its own process in `/proc/self/fd` and
  `/proc/self/net/udp6`. It runs alone in its test binary, so that no other test's socket counts.

## Blocked by

- None by ticket; the work waits for the acceptance of its ADR, as *Mode* says.

## Mode

with the human, for the acceptance of its ADR alone: the maintainer decides
[OPS-snmp-client-sockets-without-reuseaddr](../../adr/OPS-snmp-client-sockets-without-reuseaddr.md)
([OPS-claude-code-human-merges §12](../../adr/OPS-claude-code-human-merges.md)), and the
frontier sensor reads no status of an ADR. The change that accepts the ADR turns this line to
"unattended". From then on the work runs unattended:

- The new test decides criteria 1 and 2; the comparison with the package decides criterion 3;
  the review reads criterion 4; the full check decides criterion 5.
- The scope is one argument of a bind in the vendored copy, a comment, the record of the copy, and
  one test; a wrong result costs one revert.
- It guards the confidentiality of credentials, the communities in the answers (Q-4). Such a
  ticket runs unattended under
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md), and its review
  checks it against the threats of the specification (clause 9). It fits under the cap of
  clause 6.
- A wrong result shows as the new test red, or as a test of the adapter or the hub red where a
  socket of async-snmp needed the option; the revert undoes it.
- Stop: the session hands off when a UDP socket of async-snmp or the adapter turns out to need
  `SO_REUSEADDR`, when
  the patch needs a change beyond the ADR's clause 1, or when the test cannot learn the adapter's
  ports without a public function for tests alone after two attempts.
