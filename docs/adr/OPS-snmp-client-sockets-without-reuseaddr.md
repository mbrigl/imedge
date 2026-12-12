# OPS-snmp-client-sockets-without-reuseaddr: The vendored async-snmp binds its client sockets without SO_REUSEADDR

- **Status:** 🟡 proposed
- **Date:** 2026-12-12
- **Deciders:** Project maintainer
- **Applies to:** the third local change of `vendor/async-snmp/`, the option `SO_REUSEADDR` of the UDP sockets that `UdpTransportBuilder::build` binds, every UDP socket that `imedge-adapter-snmp` binds or takes, and the option on the trap socket that `passed_udp_socket` of `imedge-adapter-systemd` takes

## Context

The SNMP adapter `imedge-adapter-snmp` polls targets for G-2 through async-snmp
([OPS-crates-chosen-per-port §1](OPS-crates-chosen-per-port.md)). It binds one client socket per
core by `UdpTransport::bind("[::]:0")`, an ephemeral port. async-snmp 0.18.1 binds every such
socket with `SO_REUSEADDR`: `UdpTransportBuilder::build` in `src/transport/udp.rs` calls
`bind_udp_socket(..., true)` in `src/util.rs`. The comment there says that the option "allows
another process to bind the same port and steal traffic". It enables the option for client
sockets "where it helps with quick restarts". A UDP socket has no state after its close, so a
restart gains nothing from the option.

On Linux, an ephemeral bind of a socket with `SO_REUSEADDR` may be handed a port that another
socket with `SO_REUSEADDR` holds. A unicast datagram to that port then reaches the later socket
alone. Measured on 2026-12-12 in the Dev Container, Linux 7.3:

- Of 3000 ephemeral binds with the option in one process, 135 and, in a second run, 150 ports
  were handed out more than once.
- Of two sockets on one such port, the later one received 4 of 4 datagrams, the earlier one none.
- A bind with the option on the port of a socket without it failed with `EADDRINUSE`.

Ticket 02 of `docs/plan/backlog-defects-hygiene/` found the effect in a test of the hub. Edge
nodes of parallel tests shared a port. The node whose port was taken sent its requests, and the
agent answered them, but the answers reached the other process. Every poll of that socket timed
out while the other socket lived. One stress run of 20 failed so. An injected socket with
`SO_REUSEADDR` on each port of the node reproduced it. The same holds on a host where the edge
node shares the port range with any other program that binds this way. The stolen answers are
lost to the node, and they reach the other process.

A process may also take such a port on purpose:

- Any local user reads the ports of the node's sockets from `/proc/net/udp6`.
- A second socket with `SO_REUSEADDR` binds such a port and from then on receives every answer to
  it. The injection of ticket 02 did so as the same user.
- Linux checks a UDP bind in `udp_lib_lport_inuse` of `net/ipv4/udp.c`. It compares the users of
  the two sockets only for `SO_REUSEPORT`. So a process of another, unprivileged user can likely
  take the port too. That case was not tested here.

An answer of SNMP v1 or v2c carries the community and the data in plain text. So does an answer
of SNMPv3 without privacy (Q-4). An answer of SNMPv3 with privacy stays encrypted.

The listening sockets of the agent and the notification receiver of async-snmp already bind
without the option. The agent's sender of notifications binds through `UdpTransport::bind` in
`src/agent/notification.rs`, so the patch covers it as it covers the adapter's client sockets.
The adapter binds its own UDP sockets without the option: the trap receiver's socket where the
node binds `[traps] listen` itself, and the socket of discovery. No UDP socket of the workspace
needs `SO_REUSEADDR`. The TCP listeners of the workspace carry it from
`std::net::TcpListener::bind`; this ADR leaves them alone.

The socket that systemd passes for traps
([OPS-trap-port-by-socket-activation](OPS-trap-port-by-socket-activation.md)) carries
`SO_REUSEADDR`:

- systemd sets the option on every socket it binds for a socket unit, in `socket_address_listen`
  of `src/shared/socket-label.c`.
- `systemd.socket(5)` offers `ReusePort=`, off by default, and no setting that turns
  `SO_REUSEADDR` off.
- On port 162 a process needs `CAP_NET_BIND_SERVICE` to bind at all, since
  `net.ipv4.ip_unprivileged_port_start` is 1024 by default.
- A drop-in that moves the port to 1024 or above, as the unit's own example of 1162 does, lets
  any local process with `SO_REUSEADDR` share the port. The later socket then receives the traps.
- Clearing the option on a bound socket ends that: a later bind with the option then fails with
  `EADDRINUSE`, measured on 2026-12-12.

Clearing the option does not end a share that began before it: a socket that bound the port with
the option while systemd held it keeps receiving the IPv4 datagrams sent to the port while it stays
open, and the passed socket receives none of them. Measured on 2026-12-12 in the review of ticket
12 of `docs/plan/backlog-defects-hygiene/`. The maintainer decided on 2026-12-12 that the node
clears the option on the passed socket and accepts that gap.

async-snmp 0.18.1 offers no option to bind a client socket without `SO_REUSEADDR`. It accepts no
socket the caller bound for `UdpHandle`. The copy under `vendor/async-snmp/` may differ from the
package only in its two local changes
([OPS-async-snmp-patched-locally §3](OPS-async-snmp-patched-locally.md),
[OPS-trap-port-by-socket-activation §5](OPS-trap-port-by-socket-activation.md)). A further
change needs a new ADR ([OPS-async-snmp-patched-locally §5](OPS-async-snmp-patched-locally.md)).
The maintainer decided on 2026-12-12 to take this change by a new ADR and a ticket, and to have
an upstream report drafted.

The release 0.19.1 still binds client sockets with `SO_REUSEADDR`
(`UdpEndpointBuilder::prepare`). It adds `UdpEndpointBuilder::from_socket`, which takes a socket
the caller bound. So 0.19.1 would let the adapter bind its own sockets without the option. The
move to it changes the adapter's interface to async-snmp and needs the DES patch ported. It still
needs the copy for that patch. 0.19.1 also has `NotificationReceiverBuilder::from_socket`, which
may let the second change go too. That was read in its source, not built or tested.

## Decision

We will bind the client sockets of the vendored async-snmp without `SO_REUSEADDR` until a
release makes the patch unneeded. The node will clear the option on the trap socket that systemd
passes it.

1. **The third change to async-snmp.**
   - `UdpTransportBuilder::build` in `vendor/async-snmp/src/transport/udp.rs` must bind its
     socket without `SO_REUSEADDR`.
   - The change must leave the listening sockets of the agent and the notification receiver as
     they are.
   - The change also covers the agent's sender of notifications, which binds through
     `UdpTransport::bind`.
   - The change must carry the comment `Local patch of imedge-rs`, as
     [OPS-async-snmp-patched-locally §4](OPS-async-snmp-patched-locally.md) asks.
   - The comment in `bind_udp_socket` that names client sockets as the place for the option must
     say that this copy binds none with it.
   - `vendor/NOTICE.md` must name the change and the test that holds it.
2. **The SNMP adapter.** `imedge-adapter-snmp` must not set `SO_REUSEADDR` or `SO_REUSEPORT` on
   any UDP socket it binds or takes.
3. **The scope of the copy.**
   - This change widens
     [OPS-async-snmp-patched-locally §3](OPS-async-snmp-patched-locally.md) a second time. The
     copy differs from the package in the limit of `decode_scoped_pdu`, in
     `NotificationReceiverBuilder::socket`, and in this bind.
   - This change widens
     [OPS-trap-port-by-socket-activation §5](OPS-trap-port-by-socket-activation.md) too: the
     removal of the copy waits for all three changes, not for two.
   - The maintainer must remove this change once a release binds client sockets without
     `SO_REUSEADDR`.
   - The maintainer may instead remove it once the adapter hands its own sockets to a release
     that takes them.
   - The move to that release follows
     [OPS-crates-chosen-per-port](OPS-crates-chosen-per-port.md).
   - The maintainer must remove the copy and the patch entry of
     [OPS-async-snmp-patched-locally §6](OPS-async-snmp-patched-locally.md) only once a release
     makes all three changes unneeded.
4. **The trap socket systemd passes.**
   - `passed_udp_socket` of `imedge-adapter-systemd` must clear `SO_REUSEADDR` on the UDP socket
     it takes, before it hands the socket to the node.
   - A failure to clear the option must fail the take, as a socket of the wrong type does.
   - The socket the node binds itself for `[traps] listen` binds without the option, as clause 2
     asks.

**Out of scope:**

- the upstream report, which the maintainer decides;
- the move to async-snmp 0.19.1 or later;
- the TCP sockets of the workspace.

## Latitude

- The patch may pass `false` at the call of `bind_udp_socket`, or may add an option of the
  builder whose default is off. Either needs no ADR, as long as no UDP socket that async-snmp or
  the adapter binds sets `SO_REUSEADDR`.
- The copy may gain a unit test of the bind. The test of the adapter decides this ADR.

## Alternatives considered

- **Leave the option and retry on a timeout with a fresh socket** — the node loses its answers
  until it notices, and another process still receives them, communities included.
- **Clear the option on each client socket after its bind** — 0.18.1 gives the adapter no access
  to the socket of a `UdpTransport`, so it needs a patch of the copy too. It also comes too late
  for a bind that already shared a port: both sockets carried the option at the bind.
- **Bind each client socket in the adapter and hand it to async-snmp** — async-snmp 0.18.1 takes
  no bound socket for `UdpHandle`; adding that is a larger patch than the bind.
- **Move to async-snmp 0.19.1 and use `UdpEndpointBuilder::from_socket`** — it removes this patch
  but changes the adapter's interface to async-snmp, needs the DES patch ported, and keeps the
  copy for it. It is a move of its own under
  [OPS-crates-chosen-per-port](OPS-crates-chosen-per-port.md), not a fix of this defect.
- **Fixed ports per socket from the configuration** — an operator has to keep a port range free,
  and a fixed port with `SO_REUSEADDR` can still be shared.
- **Fix only the test of ticket 02** — the defect lies in the node; a host with other programs
  binding this way meets it too.
- **Wait for upstream** — the node keeps losing answers to whoever shares its port until a
  release.

## Sources / Prior art

- `socket(7)` of the Linux man pages, `SO_REUSEADDR`.
- async-snmp 0.18.1, `src/util.rs`, `bind_udp_socket` and its comment; `src/transport/udp.rs`,
  `UdpTransportBuilder::build`.
- async-snmp 0.19.1 and its main branch of 2026-12-06, `src/transport/udp.rs`:
  `UdpEndpointBuilder::prepare` still passes `true`; `UdpEndpointBuilder::from_socket` takes a
  bound socket. 0.19.1, `src/notification/mod.rs`: `NotificationReceiverBuilder::from_socket`.
- Linux, `net/ipv4/udp.c`, `udp_lib_lport_inuse`: the users are compared only for
  `SO_REUSEPORT`.
- systemd, `src/shared/socket-label.c`, `socket_address_listen`, which sets `SO_REUSEADDR`
  unconditionally; `systemd.socket(5)`, `ReusePort=`.
- The measurement above, a script of Python that binds 3000 dual-stack UDP sockets with the
  option to port 0 and counts the ports handed out twice.
- The hand-off of ticket 02 of `docs/plan/backlog-defects-hygiene/` and its injection `steal.py`.

## Consequences

- Positive: no other socket shares a port of the adapter, so the node gets the answers to its
  polls (G-2), on a busy host too. No other process takes a client port of the node, by chance
  or on purpose, and reads its answers, communities included (Q-4).
  Ticket 02's stress run under parallel load can decide its test again.
- Negative / trade-offs: the copy differs from upstream in three places. A bind that names a fixed
  client port in use fails with `EADDRINUSE` instead of sharing it; the adapter binds port 0 only.
  The node clears `SO_REUSEADDR` on the trap socket only once it takes it. Where the port is
  moved to 1024 or above, a socket that shared the port before the take keeps receiving the IPv4
  traps sent to it, communities included, while it stays open; the node does not see those traps.
  The maintainer accepted that gap on 2026-12-12. On port 162 no unprivileged process can bind.
- Follow-ups:
  - the move to a release of async-snmp that takes a bound client socket, together with the other
    two changes;
  - the upstream report of the option.

## Enforcement

`no_other_socket_takes_a_port_of_the_adapter_and_a_get_through_it_is_answered` in
`crates/imedge-adapter-snmp/tests/sockets.rs` will cite this ADR. It opens the adapter. On the
port of each of the adapter's client sockets it binds two dual-stack UDP sockets: one with
`SO_REUSEADDR`, and one with `SO_REUSEADDR` and `SO_REUSEPORT`. It requires each such bind to
fail. It then requires a get through the adapter to be answered by a stand-in agent. It fails
without the patch.

`no_other_socket_shares_the_port_of_the_passed_trap_socket` in
`crates/imedge-adapter-systemd/tests/activation.rs` cites this ADR for clause 4. A stand-in for
systemd passes a UDP socket named `traps` bound with `SO_REUSEADDR`. After the take, the test
requires the option off and a dual-stack bind with the option on the port to fail with
`EADDRINUSE`. It fails without the clear. A failure to clear the option cannot be caused from
outside the process; the review checks that path by reading.

**Not mechanically decidable:** that the copy differs from the package only by the three local
changes is review, as for [OPS-async-snmp-patched-locally](OPS-async-snmp-patched-locally.md).
The socket of discovery binds for IPv4 alone and only for a sweep. The test does not reach it.
That it sets neither option is review.
