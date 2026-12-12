# Ticket: No other socket shares the trap port that systemd passes

## What to build

systemd sets `SO_REUSEADDR` on every socket it binds for a socket unit, and `systemd.socket(5)`
offers no setting that turns it off. So the socket that `packaging/imedge-traps.socket` passes the
edge node for traps carries the option. On port 162 a process needs `CAP_NET_BIND_SERVICE` to
bind at all. A drop-in that moves the port to 1024 or above, as the unit's own example of 1162
does, lets any local process with `SO_REUSEADDR` bind the same port. The later socket then
receives the traps and informs, the communities of SNMP v1 and v2c included.
[OPS-snmp-client-sockets-without-reuseaddr](../../adr/OPS-snmp-client-sockets-without-reuseaddr.md)
names this in its *Context* and leaves it open.

By the maintainer's decision of 2026-12-12 the node clears `SO_REUSEADDR` on the socket systemd
passes, once it has taken it. A bind of another socket with the option on that port then fails
with `EADDRINUSE`, measured on 2026-12-12 with a socket bound with the option and cleared after.

- `passed_udp_socket` in `crates/imedge-adapter-systemd/src/activation.rs` clears `SO_REUSEADDR`
  on the UDP socket it takes, by `socket2`, without unsafe code. Its documentation says so and
  why.
- A failure to clear the option fails the take, as a socket of the wrong type does.
- The socket the node binds itself for `[traps] listen` stays as it is; it binds without the
  option.

## Acceptance criteria

- [ ] Given a stand-in for systemd that passes a UDP socket named `traps` with `SO_REUSEADDR` set,
      as systemd does, when the node's intake takes it, then a dual-stack UDP socket with
      `SO_REUSEADDR` that binds the same port fails with `EADDRINUSE`.
- [ ] Given the same stand-in, when the taken socket is read for `SO_REUSEADDR`, then the option
      is off.
- [ ] Given the intake without the change, when the test runs, then it fails; the hand-off quotes
      the failure.
- [ ] Given the change, when the tests of `imedge-adapter-systemd` and the node's test of traps
      on the passed socket run, then they pass.

## Read first

- Touches: `crates/imedge-adapter-systemd/src/activation.rs` (`passed_udp_socket`),
  `crates/imedge-adapter-systemd/tests/activation.rs` (the stand-in `SOCKET_ACTIVATION` and a new
  test).
- The ADRs:
  [OPS-trap-port-by-socket-activation](../../adr/OPS-trap-port-by-socket-activation.md) (clause
  3, the take of the socket),
  [OPS-snmp-client-sockets-without-reuseaddr](../../adr/OPS-snmp-client-sockets-without-reuseaddr.md)
  (its *Context* on the socket systemd passes).
- The golden path: the test
  `the_node_takes_the_passed_socket_and_its_children_inherit_neither_it_nor_its_variables`, whose
  Python stand-in passes the sockets as systemd does.
- The seam: `passed_udp_socket`, called by an activated test process that the stand-in starts,
  as that test does. The new test cites `OPS-trap-port-by-socket-activation`.
- `crates/imedge-node/tests/traps.rs`,
  `a_node_receives_traps_on_the_socket_systemd_passes_and_binds_none_itself`, which must keep
  passing.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The new test decides criteria 1 to 3; the existing tests decide criterion 4.
- The scope is one function of the systemd adapter and its test; a wrong result costs one revert.
- It guards the confidentiality of the communities in traps (Q-4). Such a ticket runs unattended
  under [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md), and its
  review checks it against the threats of the specification (clause 9). It fits under the cap of
  clause 6. It shares no path with ticket 11.
- A wrong result shows as the new test red, or as the node's test of traps red; the revert undoes
  it.
- Stop: the session hands off when clearing the option needs unsafe code or a new crate, or when
  the stand-in cannot pass a socket with the option set after two attempts.
