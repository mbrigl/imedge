# OPS-systemd-passes-one-trap-socket: systemd binds the trap port and the node keeps that one socket

- **Status:** 🟢 accepted
- **Date:** 2026-12-31
- **Deciders:** Project maintainer
- **Applies to:** `packaging/imedge-traps.socket` and its installation, the capabilities of `packaging/imedge.service`, `activation.rs` of `imedge-adapter-systemd` and its crate `listenfd`, the socket of the trap receiver in `imedge-adapter-snmp`, and the stop of the node in `packaging/imedge-rollback-php.sh`

## Context

An edge node receives the SNMP traps and informs of its targets (G-10), by default on UDP port
162. A port below 1024 needs `CAP_NET_BIND_SERVICE`. The unit `packaging/imedge.service` grants no
capability, since rrdcached and rrdtool, which the node starts, would inherit an ambient one; the
test `the_service_holds_no_capability_and_is_hardened` pins that. Without more, port 162 is left to
the operator: a redirect of the firewall, or a drop-in that grants the capability.

Every node starts with no SNMPv3 user, because its hub hands it the targets once it runs. The trap
receiver therefore takes new users while it runs. On a new bind of the port each time, traps sent
between the close and the bind are lost, and a privileged port needs the capability again.

systemd socket activation solves both: systemd binds the port as root and passes the socket to the
service, which needs no capability and never binds again. A new crate takes the socket: the
workspace forbids `unsafe_code`, and a file descriptor taken by its number needs unsafe code, so a
small crate with a safe interface takes it.

The protocol of socket activation is `sd_listen_fds(3)`. `LISTEN_PID` must name the process.
`LISTEN_FDS` counts the sockets from file descriptor 3 on. `LISTEN_FDNAMES` names them.
[API-mysql-hub-serves-local-socket §4](API-mysql-hub-serves-local-socket.md) already requires the
hub to take its local socket by that protocol, without a system library.

The workspace builds on async-snmp 0.20.2 from crates.io, with no copy and no patch. The copy
under `vendor/` is gone since 2026-12-30. The trap receiver reads each datagram itself and hands
it to the socketless notification processor of the release
([OPS-async-snmp-released-unpatched §7](OPS-async-snmp-released-unpatched.md)). It builds no
notification receiver of async-snmp. The clear of `SO_REUSEADDR` on the taken socket stands in
[OPS-async-snmp-released-unpatched §6](OPS-async-snmp-released-unpatched.md).

Up to 2026-12-30 the workspace built on a patched copy of async-snmp 0.18.1. Its notification
receiver held the SNMPv3 users and bound its socket itself. The first form of this decision, from
2026-12-12, fitted that copy. The node built a new receiver at each change of the users, on a
duplicate of the one socket. A local change of the copy let the receiver take that socket. That
form also grounded the clear of `SO_REUSEADDR` in the decision on the copy. The maintainer dropped
these parts on 2026-12-31, once the copy was gone.

## Decision

We will let systemd bind the edge node's trap port and pass it to the node, which keeps that one
socket.

1. **The socket unit.**
   - `packaging/imedge-traps.socket` must bind `ListenDatagram=162`, name its socket `traps` by
     `FileDescriptorName=`, and pass it to `imedge.service` by `Service=`.
   - `packaging/install.sh` must install it beside `imedge.service` and must not enable it.
   - The operator enables it, and moves the port by a drop-in of the socket unit.
   - Whoever stops the node for good must disable and stop `imedge-traps.socket` before
     `imedge.service`. This covers the operator's commands and the rollback to the PHP node by
     `packaging/imedge-rollback-php.sh`.
2. **No capability.** `packaging/imedge.service` must not grant `CAP_NET_BIND_SERVICE` or any
   other capability.
3. **Taking the socket.**
   - The node must take the socket named `traps` in `imedge-adapter-systemd`, by the crate
     `listenfd`.
   - It must take a socket only where `LISTEN_PID` names its own process.
   - It must take it before it starts a thread, since `listenfd` removes `LISTEN_PID` and
     `LISTEN_FDS` from the environment.
   - The taken socket must be close-on-exec, so that no child of the node inherits it.
   - The node must close every other socket systemd passes it.
   - The node must bind `[traps] listen` itself only where systemd passes no socket named `traps`.
4. **One socket.**
   - The trap receiver must keep its one socket until the node stops.
   - It must never bind another socket.

**Out of scope:**

- the socket of the hub, which
  [API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md) decides;
- the option `SO_REUSEADDR` on the taken socket, which
  [OPS-async-snmp-released-unpatched §6](OPS-async-snmp-released-unpatched.md) decides;
- how the trap receiver reads its socket, which
  [OPS-async-snmp-released-unpatched §7](OPS-async-snmp-released-unpatched.md) decides.

## Latitude

- The operator may leave the socket unit disabled and give `[traps] listen` an unprivileged port.
  That needs no ADR.

## Alternatives considered

- **`CAP_NET_BIND_SERVICE` in the unit** — rrdcached and rrdtool would inherit an ambient
  capability; a bounding set would have to clear it for them.
- **A redirect of the firewall to a port from 1024 up** — every host needs a rule of its own
  firewall, and a receiver that rebinds at each change of the users still loses traps.
- **Rebind the bound address at each change of the users** — the minimal fix; traps sent
  in the gap are lost, and a privileged port needs the capability again.
- **Our own code for `LISTEN_FDS`** — a file descriptor taken by its number and `remove_var` need
  unsafe code, which the workspace forbids.
- **The crate `sd-notify`** — it returns raw file descriptors, which need unsafe code again.
- **The crate `libsystemd`** — it brings more dependencies than the one socket needs.
- **A notification receiver of async-snmp per change of the users, each on a duplicate of the one
  socket** — the first form of this decision, on the copy of 0.18.1. That copy held the users per
  receiver and bound the receiver's socket itself. Changing the users of a running receiver in
  place would have needed a larger patch: every handler read them without a lock. It did not
  stand: since 2026-12-30 the trap receiver builds no notification receiver.
- **A local change of the copy by which the receiver takes a socket the caller bound** — the first
  form of this decision allowed it as a second change of the copy. It carried the comments of a
  local patch, and the notice of the copy named it. The maintainer was to drop it once a release
  took a caller's socket, and to decide on its report upstream. The copy could go only once a
  release made every local change unneeded, so the notice, not a count, listed them. It did not
  stand: release 0.20.2 made the change unneeded, and the copy is gone since 2026-12-30.
- **The clear of `SO_REUSEADDR` as a clause here too** — two ADRs in force would then state the
  same rule, and a change of one would leave the other stale.
- **Leave the clauses on the copy in force** — they name files that do not exist and a receiver
  that the trap receiver no longer builds, and a reader would take them for a rule.

## Sources / Prior art

- `sd_listen_fds(3)`: <https://www.freedesktop.org/software/systemd/man/latest/sd_listen_fds.html>
- `systemd.socket(5)`, `ListenDatagram=`, `FileDescriptorName=`, `Service=`:
  <https://www.freedesktop.org/software/systemd/man/latest/systemd.socket.html>
- `listenfd` 1.0.2, `src/unix.rs`, read before it was chosen: it validates the socket's type,
  marks it close-on-exec, and removes `LISTEN_PID` and `LISTEN_FDS`.
- [OPS-async-snmp-released-unpatched](OPS-async-snmp-released-unpatched.md), whose *Context*
  records the move to the release on 2026-12-30 and the socketless notification processor.
- The design revision of 2026-12-30, which listed the clauses that decided on the copy.

## Consequences

- Positive: port 162 needs neither a capability nor a firewall rule; the receiver never rebinds,
  so a change of the users loses no trap; the same crate serves the hub's local socket later.
- Positive: no clause of this decision names the copy of async-snmp or a file under `vendor/`.
- Negative / trade-offs:
  - The build takes one more crate, `listenfd`, under Apache-2.0.
  - `listenfd` takes a missing `LISTEN_PID` as its own; the adapter checks it first.
  - `listenfd` leaves `LISTEN_FDNAMES`, which `sd_listen_fds(3)` ignores without the other two.
  - A socket passed while `[traps]` is missing stays unread until the section returns.
  - While the socket unit listens, a trap starts the stopped service again. Stopping the node
    therefore needs the socket unit stopped first, in the operator's commands and in the
    rollback to the PHP node, whose service has the same name.
  - The node closes only the passed descriptors that are sockets of a family `listenfd` can
    check. A FIFO or a netlink socket that a drop-in adds stays open in the node and its
    children.
- Follow-ups: none.

## Enforcement

These tests cite this ADR with `Verifies:`:

- `the_trap_port_comes_from_a_socket_unit_and_the_service_binds_no_privileged_port` in
  `crates/imedge-node/tests/packaging.rs` holds the socket unit, its installation, and the
  service without a capability;
- `the_socket_of_its_name_is_taken_only_when_systemd_passed_it_to_this_process` in
  `crates/imedge-adapter-systemd/src/activation.rs` and
  `the_node_takes_the_passed_socket_and_its_children_inherit_neither_it_nor_its_variables` in
  `crates/imedge-adapter-systemd/tests/activation.rs` hold clause 3;
- `a_node_receives_traps_on_the_socket_systemd_passes_and_binds_none_itself` in
  `crates/imedge-node/tests/traps.rs` holds clause 3 at the program;
- `snmpv3_traps_reach_the_same_address_once_the_targets_name_their_user` in
  `crates/imedge-adapter-snmp/tests/traps.rs` holds clause 4;
- `the_rollback_stops_the_socket_unit_of_traps_before_the_node_and_moves_it_aside` in
  `crates/imedge-node/tests/packaging.rs` holds the stop of the socket unit before the service
  in clause 1.

`scripts/check-install.sh` verifies both units with `systemd-analyze verify` in the install job.
