# OPS-async-snmp-vendored-and-patched: async-snmp is built from a patched copy here, and every consumer names it

- **Status:** ⚪ superseded by OPS-async-snmp-from-its-release
- **Date:** 2026-12-23
- **Deciders:** Project maintainer
- **Applies to:** `vendor/`, the `[patch.crates-io]` and `exclude` entries of `Cargo.toml`, the async-snmp entry of `Cargo.lock`, the SNMP protocol crate `crates/proto-snmp/` with its README and its tests of the patched behaviour, the `[patch.crates-io]` entry of every workspace that builds it, every UDP socket that `proto-snmp` or `imedge-adapter-snmp` binds or takes, and the option `SO_REUSEADDR` on the trap socket that `passed_udp_socket` of `imedge-adapter-systemd` takes

## Context

[OPS-one-crate-per-port §1](OPS-one-crate-per-port.md) chose `async-snmp` from crates.io
for the SNMP port of G-2. Its release 0.18.1 falls short of this project in three places.

**The padding of DES.** Version 0.18.1 accepts at most 7 octets after the decrypted scoped PDU of
DES and 3DES (`decode_scoped_pdu` in `src/message/v3.rs`). pysnmp pads the plain text of DES and
3DES by `8 - len % 8` octets. So it appends a whole block of 8 octets to a scoped PDU that is a
multiple of 8 octets long. async-snmp drops such an answer, and the request times out. Against an
agent that pads so, the edge node loses about one DES or 3DES answer in eight. Section 8.1.1.2 of
RFC 3414 pads "as necessary" and says that the value of the padding is irrelevant.

**The trap socket.** The trap receiver keeps the one socket that systemd passes it
([OPS-trap-socket-passed-by-systemd](OPS-trap-socket-passed-by-systemd.md)). async-snmp 0.18.1
binds the socket of a notification receiver itself. The copy adds
`NotificationReceiverBuilder::socket`, which that ADR allows.

**The client sockets.** The SNMP side binds one client socket per core by
`UdpTransport::bind("[::]:0")`, an ephemeral port. async-snmp 0.18.1 binds every such socket with
`SO_REUSEADDR`: `UdpTransportBuilder::build` in `src/transport/udp.rs` calls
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

A test of the hub met the effect. Edge nodes of parallel tests shared a port. The node whose port
was taken sent its requests, and the agent answered them, but the answers reached the other
process. Every poll of that socket timed out while the other socket lived. An injected socket with
`SO_REUSEADDR` on each port of the node reproduced it. The same holds on a host where the edge
node shares the port range with any other program that binds this way. The stolen answers are
lost to the node, and they reach the other process.

A process may also take such a port on purpose:

- Any local user reads the ports of the node's sockets from `/proc/net/udp6`.
- A second socket with `SO_REUSEADDR` binds such a port and from then on receives every answer to
  it. The injection did so as the same user.
- Linux checks a UDP bind in `udp_lib_lport_inuse` of `net/ipv4/udp.c`. It compares the users of
  the two sockets only for `SO_REUSEPORT`. So a process of another, unprivileged user can likely
  take the port too. That case was not tested here.

An answer of SNMP v1 or v2c carries the community and the data in plain text. So does an answer
of SNMPv3 without privacy (Q-4). An answer of SNMPv3 with privacy stays encrypted.

The listening sockets of the agent and the notification receiver of async-snmp already bind
without the option. The agent's sender of notifications binds through `UdpTransport::bind` in
`src/agent/notification.rs`, so the patch covers it as it covers the client sockets. The node
binds its own UDP sockets without the option. `proto-snmp` binds the client sockets through the
patched `UdpTransport::bind`, and the socket of the sweep of discovery itself. `imedge-adapter-snmp`
binds the trap receiver's socket where the node binds `[traps] listen` itself. No UDP socket of the
workspace needs `SO_REUSEADDR`. The TCP listeners of the workspace carry it from
`std::net::TcpListener::bind`; this ADR leaves them alone.

The socket that systemd passes for traps carries `SO_REUSEADDR`:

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

Clearing the option does not end a share that began before it. A socket that bound the port with
the option while systemd held it keeps receiving the datagrams sent to the port while it stays
open, of both families where it binds both. The passed socket receives none of those. Measured on
2026-12-12. The maintainer accepted that gap on 2026-12-12.

**The consumers.** The SNMP protocol crate of
[ARC-roles-and-protocol-crates](ARC-roles-and-protocol-crates.md) takes these three
behaviours with it. Cargo honours a `[patch]` section only in the root manifest of the workspace
that builds. So the discovery solution, built in its own workspace, would get the unpatched
release, and with it a device that pads DES with a whole block would answer no request (G-2).
Since the trap receiver stands in the crate, its build fails without the patch.

**Upstream.** The state on 2026-12-22, read from the package async-snmp 0.19.1 of crates.io
(released 2026-12-01):

- the first change is still missing: `src/message/v3.rs` limits the suffix of DES and 3DES to 7
  (line 414);
- the second change is no longer needed: 0.19.0 lets a notification receiver take a supplied
  socket ("Agents and notification receivers support mixed UDP/TCP listener sets, supplied
  sockets", CHANGELOG), through `NotificationReceiverBuilder::from_socket`;
- the third change can be had without a patch: `UdpTransportBuilder::from_socket`
  (`src/transport/udp.rs` line 710) takes a socket the caller bound, which the crate can bind
  without `SO_REUSEADDR`; `UdpEndpointBuilder::prepare` still binds client sockets with the
  option;
- 0.19 breaks the interface of 0.18 and has a migration guide.

The move to 0.19 changes the interface of the SNMP side to async-snmp, needs the DES patch
ported, and still needs the copy for it. The drafts of the upstream reports stand in
`vendor/async-snmp-upstream-issue.md` and `vendor/async-snmp-upstream-issue-so-reuseaddr.md`.
They have not been sent; the maintainer decides whether and when.

A vendored copy of a dependency looks like a mistake to a reader without this record, and so does
a patch entry a consumer must carry for a crate it does not own.

## Decision

We will build async-snmp from a copy under `vendor/async-snmp/` that differs from its release only
by the local changes this record allows, keep `SO_REUSEADDR` off every UDP socket of the SNMP side,
and make every workspace that builds the SNMP protocol crate name this copy in its own patch
section, until a release makes the copy unneeded.

**The copy**

1. Cargo.toml must wire the copy through `[patch.crates-io]` and must exclude `vendor/` from the
   workspace.
2. The copy must be the published package of the version in Cargo.lock, with its licence files.
   It may leave out files that no build of the workspace reads; `vendor/NOTICE.md` names them.
3. The copy must differ from that package only in these three changes:
   - the first: the limit of `decode_scoped_pdu` for DES and 3DES accepts a whole block of
     padding, with its comment and the unit tests of that limit;
   - the second: `NotificationReceiverBuilder::socket`, as
     [OPS-trap-socket-passed-by-systemd §5](OPS-trap-socket-passed-by-systemd.md) allows;
   - the third: the bind of `UdpTransportBuilder::build` of clause 6.
4. Each changed place must carry a comment that names this project's reason and the upstream
   issue.
5. A change to the copy beyond clause 3 needs a new ADR.

**The sockets without `SO_REUSEADDR`**

6. **The third change to async-snmp.**
   - `UdpTransportBuilder::build` in `vendor/async-snmp/src/transport/udp.rs` must bind its
     socket without `SO_REUSEADDR`.
   - The change must leave the listening sockets of the agent and the notification receiver as
     they are.
   - The change also covers the agent's sender of notifications, which binds through
     `UdpTransport::bind`.
   - The change must carry the comment `Local patch of imedge-rs`, as clause 4 asks.
   - The comment in `bind_udp_socket` that names client sockets as the place for the option must
     say that this copy binds none with it.
   - `vendor/NOTICE.md` must name the change and the test that holds it.
7. **The SNMP sockets.** Neither `proto-snmp` nor `imedge-adapter-snmp` may set `SO_REUSEADDR`
   or `SO_REUSEPORT` on any UDP socket it binds or takes.
8. **The trap socket systemd passes.**
   - `passed_udp_socket` of `imedge-adapter-systemd` must clear `SO_REUSEADDR` on the UDP socket
     it takes, before it hands the socket to the node.
   - A failure to clear the option must fail the take, as a socket of the wrong type does.
   - The socket the node binds itself for `[traps] listen` binds without the option, as clause 7
     asks.

**The consumers**

9. The README of the SNMP protocol crate must state the patch entry a consumer adds. The entry
   names the git URL of this repository and a pinned revision.
10. The SNMP protocol crate must carry a test of the padding.
    - The test must fail when async-snmp drops an answer whose DES padding is a whole block.
    - The test must need no dev-dependency, so that a consumer runs it with `cargo test -p` of
      the crate in its own workspace.
11. A consumer must pin the patch entry and the SNMP protocol crate to one revision of this
    repository.

**The end of the copy**

12. The maintainer must remove the third change once a release binds client sockets without
    `SO_REUSEADDR`.
    - The maintainer may instead remove it once the adapter hands its own sockets to a release
      that takes them.
    - The move to that release follows
      [OPS-one-crate-per-port](OPS-one-crate-per-port.md).
13. The first change is unneeded once a release of async-snmp accepts a whole block of padding.
    The maintainer must remove the copy and the patch entry of clause 1 once a release makes all
    three changes unneeded, and only then. The move to that release follows
    [OPS-one-crate-per-port](OPS-one-crate-per-port.md).
14. The maintainer must supersede this ADR, ending clauses 9 to 11, once the SNMP protocol crate
    builds on a release of async-snmp that accepts a whole block of padding.

**Out of scope:**

- the upstream reports; the maintainer decides whether and when to send them;
- the move to async-snmp 0.19.1 or later, and with it the end of the second and third changes,
  for a later ADR under [OPS-one-crate-per-port](OPS-one-crate-per-port.md);
- the TCP sockets of the workspace.

## Latitude

- The maintainer may move the copy to a newer release of async-snmp that still lacks the fixes,
  with the same changes, without an ADR.
- The third change may pass `false` at the call of `bind_udp_socket`, or may add an option of the
  builder whose default is off. Either needs no ADR, as long as no UDP socket that async-snmp or
  the adapter binds sets `SO_REUSEADDR`.
- The copy may gain a unit test of the bind. The test of the adapter decides clauses 6 and 7.

## Alternatives considered

- **Wait for upstream** — the node keeps dropping about one DES or 3DES answer in eight against
  agents that pad a whole block, and keeps losing answers to whoever shares its port, until a
  release.
- **A git dependency on a fork, named in the SNMP protocol crate itself** — a git dependency
  reaches every consumer, unlike a patch. The fork needs a repository of its own, an account, a
  remote, and its upkeep. `cargo deny` refuses unknown git sources, so each consumer's
  `deny.toml` must allow the fork. A crate with a git dependency cannot be published on
  crates.io.
- **A fork published on crates.io under a name of its own** — it reaches every consumer by
  version and allows publishing the protocol crate. It is a second SNMP library to keep, released
  for three lines of change, and its name competes with the original on crates.io.
- **The fix upstream first, the extraction of the protocol crates after** — no duty for any
  consumer. The extraction would wait on a maintainer outside this project, with no date.
- **A workaround inside the protocol crate** — the first change sits in the decoding of a
  decrypted PDU inside async-snmp. No caller can reach it, so the crate cannot work around it.
- **No measure; the consumer learns it** — the discovery solution would lose the answers of the
  devices that pad a whole block, silently.
- **Change the length of the simulated data in the tests** — hides the defect of the collector
  and fixes nothing for real agents.
- **Accept any number of octets after the scoped PDU, as net-snmp does** — wider than the defect
  asks; the limit of one block keeps the rest of upstream's check of trailing data.
- **Leave the option and retry on a timeout with a fresh socket** — the node loses its answers
  until it notices, and another process still receives them, communities included.
- **Clear the option on each client socket after its bind** — 0.18.1 gives the adapter no access
  to the socket of a `UdpTransport`, so it needs a patch of the copy too. It also comes too late
  for a bind that already shared a port: both sockets carried the option at the bind.
- **Bind each client socket in the adapter and hand it to async-snmp** — async-snmp 0.18.1 takes
  no bound socket for `UdpHandle`; adding that is a larger patch than the bind.
- **Move to async-snmp 0.19.1 and use `UdpEndpointBuilder::from_socket`** — it removes the third
  change but changes the interface to async-snmp, needs the DES patch ported, and keeps the copy
  for it. It is a move of its own under
  [OPS-one-crate-per-port](OPS-one-crate-per-port.md), not a fix of this defect.
- **Fixed ports per socket from the configuration** — an operator has to keep a port range free,
  and a fixed port with `SO_REUSEADDR` can still be shared.
- **Fix only the test that met the shared port** — the defect lies in the node; a host with other
  programs binding this way meets it too.

## Sources / Prior art

- [RFC 3414, section 8.1.1.2](https://www.rfc-editor.org/rfc/rfc3414#section-8.1.1.2)
- The Cargo Book, "Overriding Dependencies", the `[patch]` section and the workspace root,
  <https://doc.rust-lang.org/cargo/reference/overriding-dependencies.html>.
- The Cargo Book, "Specifying Dependencies": Cargo looks for the named package anywhere inside a
  git repository, <https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html>.
- pysnmp, `pysnmp/proto/secmod/rfc3414/priv/des.py`, `encrypt_data`.
- async-snmp 0.18.1, `src/message/v3.rs`, `decode_scoped_pdu`; `src/util.rs`, `bind_udp_socket`
  and its comment; `src/transport/udp.rs`, `UdpTransportBuilder::build`.
- async-snmp 0.19.1 as crates.io publishes it, and its main branch of 2026-12-06: `CHANGELOG.md`,
  `src/message/v3.rs`, `src/transport/udp.rs` (`UdpEndpointBuilder::prepare` still passes `true`;
  `UdpEndpointBuilder::from_socket` takes a bound socket), `src/notification/mod.rs`
  (`NotificationReceiverBuilder::from_socket`).
- `socket(7)` of the Linux man pages, `SO_REUSEADDR`.
- Linux, `net/ipv4/udp.c`, `udp_lib_lport_inuse`: the users are compared only for
  `SO_REUSEPORT`.
- systemd, `src/shared/socket-label.c`, `socket_address_listen`, which sets `SO_REUSEADDR`
  unconditionally; `systemd.socket(5)`, `ReusePort=`.
- The measurement above, a script of Python that binds 3000 dual-stack UDP sockets with the
  option to port 0 and counts the ports handed out twice.
- `vendor/NOTICE.md`, `vendor/async-snmp-upstream-issue.md`, and
  `vendor/async-snmp-upstream-issue-so-reuseaddr.md`.

## Consequences

- Positive: DES and 3DES answers with a whole block of padding reach the collector (G-2).
- Positive: no other socket shares a port of the adapter, so the node gets the answers to its
  polls (G-2), on a busy host too. No other process takes a client port of the node, by chance or
  on purpose, and reads its answers, communities included (Q-4).
- Positive: a consumer that forgets the patch sees a failing test of the crate, or a failing
  build, instead of silent timeouts. The patch stays one copy in one repository.
- Negative / trade-offs: the build no longer takes async-snmp from crates.io, so its checksum no
  longer pins the source; review holds the copy to the published package. A path dependency has
  no source in Cargo.lock, so `cargo deny` skips its advisories and yanked checks for async-snmp
  itself. The unit tests of the copy need its dev-dependencies and do not run with the
  workspace's tests.
- Negative / trade-offs: the copy differs from upstream in three places. A bind that names a fixed
  client port in use fails with `EADDRINUSE` instead of sharing it; the adapter binds port 0 only.
- Negative / trade-offs: the node clears `SO_REUSEADDR` on the trap socket only once it takes it.
  Where the port is moved to 1024 or above, a socket that shared the port before the take keeps
  receiving the traps sent to it, communities included, while it stays open; the node does not see
  those traps. The maintainer accepted that gap. On port 162 no unprivileged process can bind.
- Negative / trade-offs: every consumer carries one line it does not own, and moves it with each
  pin. The test of clause 10 runs only where the consumer runs the crate's tests. A consumer that
  runs only its own tests is not warned.
- Follow-ups:
  - watch the releases of async-snmp for the fixes and for advisories while the copy stands;
  - the move to async-snmp 0.19 or later, which ends the second and third changes and leaves the
    first;
  - the upstream reports of the first and third changes.

## Enforcement

- `des_and_3des_answers_with_a_whole_padding_block_are_read` in
  `crates/imedge-adapter-snmp/tests/des_padding.rs` fails without the first change.
  `des_family_accepts_a_whole_padding_block` in the copy tests the limit of the decoder.
- `des_and_3des_answers_with_a_whole_padding_block_are_read` in
  `crates/proto-snmp/tests/des_padding.rs` is the test of clause 10. It decodes an answer whose
  DES padding is a whole block and fails when it is dropped.
- `scripts/check-outside-consumer.sh` builds the protocol crates in an outside workspace with the
  patch entry and runs the test of clause 10 there. It fails when that workspace builds without the
  patch entry.
- `no_other_socket_takes_a_port_of_the_adapter_and_a_get_through_it_is_answered` in
  `crates/imedge-adapter-snmp/tests/sockets.rs` holds clauses 6 and 7. On the port of each client
  socket that `proto-snmp` binds for the adapter's collector, it binds two dual-stack UDP sockets:
  one with `SO_REUSEADDR`, and one with `SO_REUSEADDR` and `SO_REUSEPORT`. It requires each such
  bind to fail. It then requires a get through the adapter to be answered by a stand-in agent. It
  fails without the third change.
- `no_other_socket_shares_the_port_of_the_passed_trap_socket` in
  `crates/imedge-adapter-systemd/tests/activation.rs` holds clause 8. A stand-in for systemd
  passes a UDP socket named `traps` bound with `SO_REUSEADDR`. After the take, the test requires
  the option off and a dual-stack bind with the option on the port to fail with `EADDRINUSE`. It
  fails without the clear.

Each of these tests and the script cites this ADR with `Verifies:`.

**Not mechanically decidable:** these parts, since no test of this workspace can reach them:

- that the copy matches the published package outside the three changes (clauses 2 and 3), and
  that the copy goes once upstream makes it unneeded (clauses 12 and 13), are review;
- a failure to clear the option on the trap socket cannot be caused from outside the process; the
  review checks that path of clause 8 by reading;
- the socket of discovery binds for IPv4 alone and only for a sweep. The test does not reach it.
  That it sets neither option is review;
- clause 9 is held by the review of the crate's README; clauses 11 and 14 concern other
  repositories and releases upstream.
