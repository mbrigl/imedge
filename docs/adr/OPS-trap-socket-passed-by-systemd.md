# OPS-trap-socket-passed-by-systemd: systemd binds the trap port and the node keeps that one socket

- **Status:** 🟡 proposed
- **Date:** 2026-12-12
- **Deciders:** Project maintainer
- **Applies to:** `packaging/imedge-traps.socket` and its installation, the capabilities of `packaging/imedge.service`, `activation.rs` of `imedge-adapter-systemd` and its crate `listenfd`, the socket of the trap receiver in `imedge-adapter-snmp`, the stop of the node in `packaging/imedge-rollback-php.sh`, and the second local change of `vendor/async-snmp`
- **Supersedes:** [OPS-trap-port-by-socket-activation](OPS-trap-port-by-socket-activation.md)

## Context

This ADR restates
[OPS-trap-port-by-socket-activation](OPS-trap-port-by-socket-activation.md), accepted on
2026-12-04, with two changes to its decision. That ADR counts the local changes of the vendored
async-snmp as two: its clause 5 lets the copy go once a release makes "both changes" unneeded,
and its *Negative* consequences and *Enforcement* say "two". On 2026-12-12 the maintainer accepted
[OPS-snmp-client-sockets-without-reuseaddr](OPS-snmp-client-sockets-without-reuseaddr.md). It adds
a third change, and its clause 3 widens clause 5 of the old ADR to all three. An accepted ADR is
immutable
([NUC-decisions-are-proposed-then-accepted §6](NUC-decisions-are-proposed-then-accepted.md)), so a
reader of the old ADR alone still reads two. The design revision of 2026-12-12 proposes this
restatement. Its clause 5 counts no changes. It names `vendor/NOTICE.md` as the list of the local
changes, so that a further change does not leave this ADR stale again. Clause 3 gains a pointer
to the clear of `SO_REUSEADDR` that the newer ADR decides. The *Negative* consequences and the
*Enforcement* follow clause 5, and two alternatives are added. The rest of the decision is the
old one, word for word, and the context below is the old one's.

An edge node receives the SNMP traps and informs of its targets (G-10), by default on UDP port
162. A port below 1024 needs `CAP_NET_BIND_SERVICE`. The unit `packaging/imedge.service` grants no
capability, since rrdcached and rrdtool, which the node starts, would inherit an ambient one; the
test `the_service_holds_no_capability_and_is_hardened` pins that. Ticket 12 of the hub therefore
left port 162 to the operator: a redirect of the firewall, or a drop-in that grants the capability.

The receiver of ticket 12 runs on the notification receiver of async-snmp
([OPS-crates-chosen-per-port §1](OPS-crates-chosen-per-port.md)). async-snmp 0.18.1 holds the
SNMPv3 users per receiver and binds the receiver's socket itself. Every node starts with no SNMPv3
user, because its hub hands it the targets once it runs. So the receiver had to be built anew, on
a new bind of the port, whenever the users changed. The review of ticket 12 found that path
untested, and found it rebound the configured address instead of the bound one. Traps sent between
the close and the bind were lost, and a privileged port needed the capability again.

systemd socket activation solves both: systemd binds the port as root and passes the socket to the
service, which needs no capability and never binds again. The maintainer decided on 2026-12-04 to
build it as part of the rework of ticket 12.

Three things in that design are architecture-relevant:

- the new socket unit and the service's lack of any capability;
- a new crate: the workspace forbids `unsafe_code`, and a file descriptor taken by its number
  needs unsafe code, so a small crate with a safe interface takes the socket;
- a second change to the vendored async-snmp, which
  [OPS-async-snmp-patched-locally §5](OPS-async-snmp-patched-locally.md) allows only by a new ADR.

The protocol of socket activation is `sd_listen_fds(3)`. `LISTEN_PID` must name the process.
`LISTEN_FDS` counts the sockets from file descriptor 3 on. `LISTEN_FDNAMES` names them.
[API-mysql-hub-serves-local-socket §4](API-mysql-hub-serves-local-socket.md) already requires the
hub to take its local socket by that protocol, without a system library.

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
   - The node must clear `SO_REUSEADDR` on the taken socket, as
     [OPS-snmp-client-sockets-without-reuseaddr §4](OPS-snmp-client-sockets-without-reuseaddr.md)
     decides.
4. **One socket.**
   - The trap receiver must keep its one socket until the node stops.
   - It must never bind another socket.
   - It must build each notification receiver of async-snmp on a duplicate of that socket.
5. **The second change to async-snmp.**
   - `vendor/async-snmp` may add `NotificationReceiverBuilder::socket`, by which `build` takes a
     socket the caller bound instead of binding one.
   - The change must carry the comments `Local patch of imedge-rs`, as
     [OPS-async-snmp-patched-locally §4](OPS-async-snmp-patched-locally.md) asks.
   - `vendor/NOTICE.md` must name it.
   - The maintainer must remove it once a release of async-snmp takes a socket the caller bound.
   - This change widens
     [OPS-async-snmp-patched-locally §3](OPS-async-snmp-patched-locally.md) by this method.
   - `vendor/NOTICE.md` lists every local change of the copy. The ADRs in force that allow them
     decide which changes the copy may carry.
   - The maintainer must remove the copy and the patch entry of
     [OPS-async-snmp-patched-locally §6](OPS-async-snmp-patched-locally.md) only once a release
     makes every local change of the copy unneeded. The maintainer may drop one change from the
     copy once a release makes that one unneeded.

**Out of scope:** the socket of the hub, which
[API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md) decides; the report of
the change to upstream, which the maintainer decides.

## Latitude

- The operator may leave the socket unit disabled and give `[traps] listen` an unprivileged port.
  That needs no ADR.

## Alternatives considered

- **`CAP_NET_BIND_SERVICE` in the unit** — rrdcached and rrdtool would inherit an ambient
  capability; a bounding set would have to clear it for them.
- **A redirect of the firewall to a port from 1024 up** — every host needs a rule of its own
  firewall, and the rebuild of the receiver still rebinds.
- **Rebind the bound address at each change of the users** — the review's minimal fix; traps sent
  in the gap are lost, and a privileged port needs the capability again.
- **Change the users of async-snmp in place** — a larger patch of the copy: the users sit in the
  receiver's shared state, which every handler reads without a lock.
- **Leave the old ADR as it stands until the next normalization** — a normalization restates
  every ADR anyway, and the acceptance of this restatement moves seven `Verifies:` markers and the
  links of the documents that name the old ADR. Until then, a reader of the old ADR alone reads
  that the copy goes once two changes are unneeded, and only the ADR that widened it says three.
- **Count three changes in clause 5** — the count goes stale again with a fourth change.
- **Our own code for `LISTEN_FDS`** — a file descriptor taken by its number and `remove_var` need
  unsafe code, which the workspace forbids.
- **The crate `sd-notify`** — it returns raw file descriptors, which need unsafe code again.
- **The crate `libsystemd`** — it brings more dependencies than the one socket needs.

## Sources / Prior art

- `sd_listen_fds(3)`: <https://www.freedesktop.org/software/systemd/man/latest/sd_listen_fds.html>
- `systemd.socket(5)`, `ListenDatagram=`, `FileDescriptorName=`, `Service=`:
  <https://www.freedesktop.org/software/systemd/man/latest/systemd.socket.html>
- `listenfd` 1.0.2, `src/unix.rs`, read before it was chosen: it validates the socket's type, marks
  it close-on-exec, and removes `LISTEN_PID` and `LISTEN_FDS`.
- RFC 3414, section 2.2: the engine's time never goes back within one value of its boots.

## Consequences

- Positive: port 162 needs neither a capability nor a firewall rule; the receiver never rebinds,
  so a change of the users loses no trap; the same crate serves the hub's local socket later.
- Negative / trade-offs:
  - The build takes one more crate, `listenfd`, under Apache-2.0.
  - `listenfd` takes a missing `LISTEN_PID` as its own; the adapter checks it first.
  - `listenfd` leaves `LISTEN_FDNAMES`, which `sd_listen_fds(3)` ignores without the other two.
  - The vendored copy differs from upstream in every local change `vendor/NOTICE.md` lists, this
    method among them.
  - A socket passed while `[traps]` is missing stays unread until the section returns.
  - While the socket unit listens, a trap starts the stopped service again. Stopping the node
    therefore needs the socket unit stopped first, in the operator's commands and in the
    rollback to the PHP node, whose service has the same name.
  - The node closes only the passed descriptors that are sockets of a family `listenfd` can
    check. A FIFO or a netlink socket that a drop-in adds stays open in the node and its
    children.
- Follow-ups: the move of async-snmp to a release that takes a bound socket.

## Enforcement

These tests cite
[OPS-trap-port-by-socket-activation](OPS-trap-port-by-socket-activation.md) and will cite this ADR
once its acceptance moves their markers:

- `the_trap_port_comes_from_a_socket_unit_and_the_service_binds_no_privileged_port` in
  `crates/imedge-node/tests/packaging.rs` holds the socket unit, its installation, and the
  service without a capability;
- `the_socket_of_its_name_is_taken_only_when_systemd_passed_it_to_this_process` and
  `the_node_takes_the_passed_socket_and_its_children_inherit_neither_it_nor_its_variables` of
  `imedge-adapter-systemd` hold clause 3;
- `a_node_receives_traps_on_the_socket_systemd_passes_and_binds_none_itself` in
  `crates/imedge-node/tests/traps.rs` holds clause 3 at the program;
- `snmpv3_traps_reach_the_same_address_once_the_targets_name_their_user` in
  `crates/imedge-adapter-snmp/tests/traps.rs` holds clauses 4 and 5;
- `the_rollback_stops_the_socket_unit_of_traps_before_the_node_and_moves_it_aside` in
  `crates/imedge-node/tests/packaging.rs` holds the stop of the socket unit before the service
  in clause 1.

`scripts/check-install.sh` verifies both units with `systemd-analyze verify` in the install job.

**Not mechanically decidable:** that the copy of async-snmp differs from the package only by the
local changes `vendor/NOTICE.md` lists is review, as for
[OPS-async-snmp-patched-locally](OPS-async-snmp-patched-locally.md).
