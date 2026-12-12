# OPS-snmp-client-sockets-without-reuseaddr: The vendored async-snmp binds its client sockets without SO_REUSEADDR

- **Status:** 🟡 proposed
- **Date:** 2026-12-12
- **Deciders:** Project maintainer
- **Applies to:** the third local change of vendor/async-snmp, the option `SO_REUSEADDR` of the UDP sockets that `UdpTransportBuilder::build` binds, and every UDP socket that `imedge-adapter-snmp` binds or takes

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
lost to the node. They also reach the other process. An answer of SNMP v1 or v2c carries the
community in plain text (Q-4). Whether a process of another user can take the port so was not
tested here.

The agent and the notification receiver of async-snmp already bind without the option. The
adapter's own sockets bind without it: the trap receiver's socket of
[OPS-trap-port-by-socket-activation](OPS-trap-port-by-socket-activation.md), the socket systemd
passes for it, and the socket of discovery. No socket of the workspace needs `SO_REUSEADDR`.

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
needs the copy.

## Decision

We will bind the client sockets of the vendored async-snmp without `SO_REUSEADDR` until a
release makes the patch unneeded.

1. **The third change to async-snmp.**
   - `UdpTransportBuilder::build` in `vendor/async-snmp/src/transport/udp.rs` must bind its
     socket without `SO_REUSEADDR`.
   - The change must leave the bind of the agent's and the notification receiver's sockets as
     they are.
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
   - The maintainer must remove this change once a release binds client sockets without
     `SO_REUSEADDR`.
   - The maintainer may instead remove it once the adapter hands its own sockets to a release
     that takes them.
   - The move to that release follows
     [OPS-crates-chosen-per-port](OPS-crates-chosen-per-port.md).
   - The maintainer must remove the copy and the patch entry of
     [OPS-async-snmp-patched-locally §6](OPS-async-snmp-patched-locally.md) only once a release
     makes all three changes unneeded.

**Out of scope:** the upstream report, which the maintainer decides; the move to async-snmp 0.19.1
or later.

## Latitude

- The patch may pass `false` at the call of `bind_udp_socket`, or may add an option of the
  builder whose default is off. Either needs no ADR, as long as no socket of the workspace binds
  with `SO_REUSEADDR`.
- The copy may gain a unit test of the bind. The test of the adapter decides this ADR.

## Alternatives considered

- **Leave the option and retry on a timeout with a fresh socket** — the node loses its answers
  until it notices, and another process still receives them, communities included.
- **Bind each client socket in the adapter and hand it to async-snmp** — async-snmp 0.18.1 takes
  no bound socket for `UdpHandle`; adding that is a larger patch than the bind.
- **Move to async-snmp 0.19.1 and use `UdpEndpointBuilder::from_socket`** — it removes this patch
  but changes the adapter's interface to async-snmp, needs the DES patch ported, and keeps the
  copy. It is a move of its own under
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
  bound socket.
- The measurement above, a script of Python that binds 3000 dual-stack UDP sockets with the
  option to port 0 and counts the ports handed out twice.
- The hand-off of ticket 02 of `docs/plan/backlog-defects-hygiene/` and its injection `steal.py`.

## Consequences

- Positive: no other socket shares a port of the adapter, so the node gets the answers to its
  polls (G-2), on a busy host too, and no other process receives a community meant for it (Q-4).
  Ticket 02's stress run under parallel load can decide its test again.
- Negative / trade-offs: the copy differs from upstream in three places. A bind that names a fixed
  client port in use fails with `EADDRINUSE` instead of sharing it; the adapter binds port 0 only.
- Follow-ups: the move to a release of async-snmp that takes a bound client socket, together with
  the other two changes; the upstream report of the option.

## Enforcement

`no_other_socket_takes_a_port_of_the_adapter_and_its_gets_are_answered` in
`crates/imedge-adapter-snmp/tests/sockets.rs` will cite this ADR. It opens the adapter and
binds a dual-stack UDP socket with `SO_REUSEADDR` on the port of each of the adapter's sockets. It
requires each such bind to fail. It then requires a get through the adapter to be answered by a
stand-in agent. It fails without the patch.

**Not mechanically decidable:** that the copy differs from the package only by the three local
changes is review, as for [OPS-async-snmp-patched-locally](OPS-async-snmp-patched-locally.md).
