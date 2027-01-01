# OPS-async-snmp-released-unpatched: async-snmp is built from its release on crates.io with no patch under any table, and the SNMP sockets keep SO_REUSEADDR off

- **Status:** 🟢 accepted
- **Date:** 2027-01-01
- **Deciders:** Project maintainer
- **Applies to:** `vendor/`, the `[patch]` tables and the `exclude` entry of `Cargo.toml`, the async-snmp entry of `Cargo.lock`, the SNMP protocol crate `crates/proto-snmp/` with its README and its test of the padding, the dependency entry by which a workspace outside this repository builds it, `scripts/check-outside-consumer.sh`, every UDP socket that `proto-snmp` or `imedge-adapter-snmp` binds or takes, and the option `SO_REUSEADDR` on the trap socket that `passed_udp_socket` of `imedge-adapter-systemd` takes

## Context

[OPS-one-crate-per-port §1](OPS-one-crate-per-port.md) chose `async-snmp` from crates.io for the
SNMP port of G-2. Its release 0.18.1 fell short of this project in three places.

**The padding of DES.** 0.18.1 accepted at most 7 octets after the decrypted scoped PDU of DES and
3DES. pysnmp pads the plain text of DES and 3DES by `8 - len % 8` octets. So it appends a whole
block of 8 octets to a scoped PDU whose length is a multiple of 8. 0.18.1 dropped such an answer,
and the request timed out. Against an agent that pads so, the edge node lost about one DES or 3DES
answer in eight. Section 8.1.1.2 of RFC 3414 pads "as necessary", and the value of the padding is
irrelevant to it.

**The client sockets.** The SNMP side binds one client socket per core on an ephemeral port. 0.18.1
bound every such socket with `SO_REUSEADDR`. A UDP socket has no state after its close, so a
restart gains nothing from the option. On Linux, an ephemeral bind with the option may be handed a
port that another socket with the option holds. A unicast datagram to that port then reaches the
later socket alone. Measured on 2026-12-12 in the Dev Container, Linux 7.3:

- Of 3000 ephemeral binds with the option in one process, 135 and, in a second run, 150 ports
  were handed out more than once.
- Of two sockets on one such port, the later one received 4 of 4 datagrams, the earlier one none.
- A bind with the option on the port of a socket without it failed with `EADDRINUSE`.

A test of the hub met the effect: edge nodes of parallel tests shared a port, and every poll of one
of them timed out. A process may also take such a port on purpose:

- Any local user reads the ports of the node's sockets from `/proc/net/udp6`.
- A second socket with `SO_REUSEADDR` binds such a port and from then on receives every answer to
  it.
- Linux compares the users of the two sockets only for `SO_REUSEPORT` (`udp_lib_lport_inuse` of
  `net/ipv4/udp.c`). So a process of another, unprivileged user can likely take the port too. That
  case was not tested.

An answer of SNMP v1 or v2c carries the community and the data in plain text. So does an answer
of SNMPv3 without privacy (Q-4). No UDP socket of the workspace needs `SO_REUSEADDR`. The TCP
listeners carry it from `std::net::TcpListener::bind`, and this decision leaves them alone.

**The trap socket.** The trap receiver keeps the one socket that systemd passes it
([OPS-systemd-passes-one-trap-socket](OPS-systemd-passes-one-trap-socket.md)). That socket carries
`SO_REUSEADDR`:

- systemd sets the option on every socket it binds for a socket unit, in `socket_address_listen`
  of `src/shared/socket-label.c`. `systemd.socket(5)` has no setting that turns it off.
- On port 162 a process needs `CAP_NET_BIND_SERVICE` to bind at all.
- A drop-in that moves the port to 1024 or above lets any local process with the option share the
  port. The later socket then receives the traps.
- Clearing the option on the bound socket ends that: a later bind with the option then fails with
  `EADDRINUSE`, measured on 2026-12-12.

Clearing the option does not end a share that began before it. A socket that bound the port while
systemd held it keeps receiving the datagrams sent to the port while it stays open. The maintainer
accepted that gap on 2026-12-12.

**The consumers.** Cargo honours a `[patch]` section only in the root manifest of the workspace
that builds. While the copy stood, a consumer in its own workspace got the unpatched release
unless it carried the patch entry itself, and lost the DES answers with a whole block of padding
(G-2).

**The history.** Up to 2026-12-30 the workspace built async-snmp from a patched copy of 0.18.1
under `vendor/async-snmp/`, wired through `[patch.crates-io]`. The copy had three local changes:

- DES and 3DES accepted a whole block of padding after the scoped PDU;
- the trap receiver took the socket systemd passes;
- client sockets were bound without `SO_REUSEADDR`.

Every consumer named the copy by a patch entry of its own. The release 0.20.2 of 2026-12-27 made all
three changes unneeded. The package on crates.io, built from the tag `v0.20.2` (`49026fb`), shows:

- **The padding.** `accepts_nonstandard_padding` in `src/message/v3.rs` accepts eight octets
  after an 8-octet-aligned scoped PDU for DES and 3DES. The default decode configuration turns
  `scoped_pdu_nonstandard_padding` on (`src/compatibility.rs`). A strict configuration turns it
  off.
- **The client sockets.** `UdpEndpointBuilder::bind` "binds without address reuse"
  (`src/transport/udp.rs`). The changelog of 0.20.2 says the same of every UDP polling endpoint,
  and that "caller-supplied sockets retain their options".
- **The trap socket.** The socketless `NotificationProcessor` (`src/notification/processor.rs`)
  hands back the Inform and its response apart. The caller then sends the response only once it
  has taken the trap. A standalone notification receiver of the release takes a configured socket
  too, but it sends the response to an Inform before it delivers the Inform.

The releases 0.19 and 0.20 changed the interface in 39 places that the changelog marks as breaking.
Since 2026-12-30 the workspace builds `proto-snmp` on 0.20.2 from crates.io, and `vendor/` is
gone. The throughput of Q-1 was measured again before that move merged: the CPU per 1,000 targets
rose from 0.035 to 0.048, and the maintainer accepted it.

The move first forbade a patch entry of async-snmp only under `[patch.crates-io]`. Cargo applies a
patch of crates.io under more keys. On cargo 1.100.0, on 2026-12-31, it applied a patch under the
URL of the index of crates.io, also with `.git`, a trailing `/`, `http`, or other letter case. It
applied one under another key that names the crate by `package`. It did not apply one under the
sparse URL `sparse+https://index.crates.io/`. So the test of the release reads every table of
`[patch]`, and clause 2 forbids an entry under any of them.

The forces:

- G-2 asks every authentication and privacy protocol, DES and 3DES among them.
- G-13 asks that a workspace outside this repository builds the protocol crates at a pinned
  revision and reads a DES answer with a whole block of padding.
- The discovery solution builds `proto-snmp` from this repository. It still carries the patch
  entry of the old copy in its own manifest, and plans its own move to the release.
- [OPS-protocol-crates-here-unpublished](OPS-protocol-crates-here-unpublished.md) keeps the
  protocol crates in this workspace, unpublished.
- [OPS-uncached-crate-check-runs-offline §3](OPS-uncached-crate-check-runs-offline.md) ends the
  exception of a check once the build fetches the crate it needs. The outside consumer check
  needs only the release, which the build fetches.
- The rules of the sockets stay true without the copy. Each UDP socket the SNMP side binds or
  takes must not share its port. A caller-supplied socket keeps its options, so the trap socket
  systemd passes still carries the option that the socket unit set.

## Decision

We will build `proto-snmp` on the crates.io release of async-snmp, with no copy and no patch, and
keep `SO_REUSEADDR` and `SO_REUSEPORT` off every SNMP UDP socket.

**The release**

1. `proto-snmp` must depend on async-snmp from crates.io at a version that is at least 0.20.2.
   - Cargo.lock must name crates.io as the source of async-snmp.
   - The features follow [OPS-one-crate-per-port §1](OPS-one-crate-per-port.md).
2. The workspace must hold no copy of async-snmp and no `vendor/`.
   - No table of `[patch]` in `Cargo.toml` may hold an entry of async-snmp, under its name or under
     another key with `package = "async-snmp"`.
   - The table may be `crates-io`, a URL of an index, a registry's name, or any other key.
3. `proto-snmp` must decode SNMPv3 answers with a configuration that accepts a whole block of
   DES and 3DES padding. It must not turn the strict configuration on.
4. A move to a later release follows
   [OPS-one-crate-per-port](OPS-one-crate-per-port.md). A move to a fork or a copy needs a new
   ADR.

**The sockets without `SO_REUSEADDR`**

5. **The SNMP sockets.** Neither `proto-snmp` nor `imedge-adapter-snmp` may set `SO_REUSEADDR`
   or `SO_REUSEPORT` on any UDP socket it binds or takes. Neither may hand async-snmp a socket that
   carries either option.
6. **The trap socket systemd passes.**
   - `passed_udp_socket` of `imedge-adapter-systemd` must clear `SO_REUSEADDR` on the UDP socket
     it takes, before it hands the socket to the node.
   - A failure to clear the option must fail the take, as a socket of the wrong type does.
   - The socket the node binds itself for `[traps] listen` binds without the option, as clause 5
     asks.
7. **The trap receiver** must keep its socket and read each datagram itself. It must hand each
   datagram to the socketless notification processor of the release. It must send the response
   to an Inform only once the caller has taken its trap. It must bind no socket of its own.
   - On Linux it must send each answer to a unicast datagram from the address the datagram
     reached, by `IP_PKTINFO` and `IPV6_RECVPKTINFO`. Elsewhere the kernel picks the source.

**The consumers**

8. The README of the SNMP protocol crate must state the dependency entry of a consumer. The entry
   names the git URL of this repository and a pinned revision, and no patch entry.
9. The SNMP protocol crate must carry a test of the padding.
   - The test must fail when async-snmp drops an answer whose DES padding is a whole block.
   - The test must need no dev-dependency, so that a consumer runs it with `cargo test -p` of the
     crate in its own workspace.
10. `scripts/check-outside-consumer.sh` must build the protocol crates in a workspace outside this
    repository by the entry of clause 8, and run the test of clause 9 there.

**Out of scope:**

- the move of the protocol crates to a repository of their own, and their publication;
- how the discovery solution moves off the patch entry;
- the public interface of `proto-snmp`, which this decision leaves as it is;
- the upstream reports of the three changes of the old copy, which the release has made moot;
- `.cargo/config.toml`: a patch there changes the source that Cargo.lock names, which clause 1
  catches. A source replacement there keeps crates.io in the lock and is left to review;
- the TCP sockets of the workspace.

## Latitude

- Clause 3 may be met by the default decode configuration of the release or by a configuration
  that names the option. Either needs no ADR.
- The test of clause 9 may build its answer with items of the release or by hand. Either needs no
  ADR, as long as it needs no dev-dependency.

## Alternatives considered

- **Forbid a patch entry only under `[patch.crates-io]`.** The first wording of the move to the
  release. Rejected: cargo applies a patch of crates.io under other keys too, and the test
  already reads every table.
- **Forbid only the keys cargo applies to crates.io.** The URL of the index in its spellings, and
  the registry names of `.cargo/config.toml`. Rejected: the list depends on the version of cargo
  and on a file outside `Cargo.toml`. A patch of async-snmp under any other source has no use here
  either.
- **Hand the trap socket to the managed notification receiver of the release.** It holds the
  socket and answers each Inform itself. Rejected: it acknowledges an Inform before the caller
  takes its trap. An Inform the intake refuses or cannot queue would be acknowledged and lost.
- **Keep the copy and move it to 0.20.2 with no change.** It keeps `vendor/` and the patch entry
  for every consumer, and holds nothing the release lacks. Rejected: the copy costs 107,000 lines
  in the tree, the patch entry in every consumer, and a review of each move against the release.
- **Stay on the patched copy of 0.18.1.** The workspace did so up to 2026-12-30, since no release
  held the three changes until 0.20.2. Its rules:
  - `Cargo.toml` wired the copy through `[patch.crates-io]` and excluded `vendor/`.
  - The copy was the published package of the version in Cargo.lock, with its licence files.
    `vendor/NOTICE.md` named the files it left out.
  - It differed from that package only in the three changes. Each changed place named this
    project's reason and the upstream issue. A further change needed a new ADR.
  - The third change bound `UdpTransportBuilder::build` without `SO_REUSEADDR`. It also covered
    the agent's sender of notifications, and left the listening sockets as they were. It carried
    the comment `Local patch of imedge-rs`, and `vendor/NOTICE.md` named it and its test.
  - The third change could pass `false` to `bind_udp_socket` or add a builder option that is off
    by default. The copy could gain a unit test of the bind.
  - The README stated the patch entry a consumer adds. A consumer pinned the patch entry and the
    crate to one revision of this repository.
  - The maintainer could move the copy to a newer release that still lacked the fixes, with the
    same changes, without an ADR.
  - Each change was to go once a release made it unneeded. The third could also go once the
    adapter handed its own sockets to a release that took them. The copy was to go once a release
    made all three unneeded, and only then. The release of the padding was to end the patch entry
    of the consumers.

  It did not stand: every fix upstream after 0.18.1 stayed out, among them the replies heard
  during the backoff of a retry and the limits of `msgMaxSize`. The protocol crates stayed
  unpublishable, and every consumer carried a line it did not own. A path dependency has no source
  in Cargo.lock, so `cargo deny` skipped async-snmp itself. The gap to the release grew with each
  release, and 0.20.2 made all three changes unneeded.
- **Wait for upstream, with no copy.** Rejected then: the node would have kept dropping about one
  DES or 3DES answer in eight, and losing answers to whoever shared its port.
- **A git dependency on a fork, named in the SNMP protocol crate.** It reaches every consumer,
  unlike a patch. Rejected: the fork needs a repository, an account, and its upkeep. Each
  consumer's `deny.toml` must allow it, and a crate with a git dependency cannot be published.
- **A fork of async-snmp on crates.io.** It would let the crates be published without the
  release. It is a second SNMP library to keep, and its name competes with the original. The
  release has made it unneeded.
- **Move to 0.19.1, which takes a configured socket already.** It still lacks the whole block of
  padding of DES and 3DES, and the bind without the option. The copy would stay for two changes.
- **Move after the protocol crates leave this repository.** The new repository would start with
  the copy and the patch entry. Its first release could not be published. The tests that hold the
  sockets, the traps, and the simulator walks would stay here, and a defect of the move would show
  only when this workspace takes the crate up.
- **No test of the padding; the consumer learns it.** The discovery solution would lose the
  answers of the devices that pad a whole block, silently.
- **Change the length of the simulated data in the tests.** It hides the defect and fixes nothing
  for real agents.
- **Leave the option and retry on a timeout with a fresh socket.** The node loses its answers
  until it notices, and another process still receives them, communities included.
- **Clear the option on each client socket after its bind.** It comes too late for a bind that
  already shared a port: both sockets carried the option at the bind.
- **Fixed ports per socket from the configuration.** An operator has to keep a port range free,
  and a fixed port with `SO_REUSEADDR` can still be shared.
- **Fix only the test that met the shared port.** The defect lies in the node. A host with other
  programs that bind this way meets it too.

## Sources / Prior art

- async-snmp 0.20.2 as crates.io publishes it, from the tag `v0.20.2` (`49026fb`) of
  <https://github.com/lukeod/async-snmp>: `CHANGELOG.md` for 0.19.0 to 0.20.2, `src/message/v3.rs`
  (`accepts_nonstandard_padding`), `src/compatibility.rs`, `src/lib.rs` (the table of the decode
  options), `src/transport/udp.rs` (`UdpEndpointBuilder::bind`, `from_socket`),
  `src/transport/listener.rs`, and `src/notification/mod.rs` (`listener`).
- The crates.io API on 2026-12-29: async-snmp 0.20.2, published 2026-12-27.
- The keys of `[patch]` that cargo 1.100.0 applies, tried with `cargo tree --offline` on a path
  copy of a cached crate on 2026-12-31.
- The benchmark of the move on 2026-12-30: the Rust node before and after, capped at 1,250
  targets.
- RFC 3414, section 8.1.1.2: the padding of DES "as necessary",
  <https://www.rfc-editor.org/rfc/rfc3414#section-8.1.1.2>.
- pysnmp, `pysnmp/proto/secmod/rfc3414/priv/des.py`, `encrypt_data`.
- async-snmp 0.18.1: `src/message/v3.rs` (`decode_scoped_pdu`), `src/util.rs` (`bind_udp_socket`
  and its comment), and `src/transport/udp.rs` (`UdpTransportBuilder::build`).
- The Cargo Book, "Overriding Dependencies", the `[patch]` section and the workspace root,
  <https://doc.rust-lang.org/cargo/reference/overriding-dependencies.html>.
- `socket(7)` of the Linux man pages, `SO_REUSEADDR`; Linux, `net/ipv4/udp.c`,
  `udp_lib_lport_inuse`.
- systemd, `src/shared/socket-label.c`, `socket_address_listen`; `systemd.socket(5)`,
  `ReusePort=`.
- The measurements of `SO_REUSEADDR` on Linux of 2026-12-12: a script of Python bound 3000
  dual-stack UDP sockets with the option to port 0 and counted the ports handed out twice.

## Consequences

- Positive: DES and 3DES answers with a whole block of padding reach the collector (G-2).
- Positive: no other socket shares a port of the adapter, so the node gets the answers to its
  polls (G-2). No other process takes a client port of the node and reads its answers,
  communities included (Q-4).
- Positive: a consumer builds the protocol crates by one dependency entry, with no patch entry.
  A consumer that runs the crate's tests sees a failing test where async-snmp drops the padding.
- Positive: the outside consumer check needs no crate the build lacks, and runs in `nuc gate`.
- Positive: a patch of async-snmp fails the test under any key, whichever spelling cargo takes.
- Negative / trade-offs: in `nuc gate` the outside consumer check builds `HEAD`, not the working
  tree, and each run leaves a checkout of about 33 MB in Cargo's git cache.
- Negative / trade-offs: the node clears `SO_REUSEADDR` on the trap socket only once it takes it.
  Where the port is moved to 1024 or above, a socket that shared the port before the take keeps
  receiving the traps sent to it while it stays open. The maintainer accepted that gap. On port
  162 no unprivileged process can bind.
- Negative / trade-offs: the test of clause 9 runs only where a consumer runs the crate's tests.
  A consumer that runs only its own tests is not warned.
- Negative / trade-offs: the CPU per 1,000 targets of the Rust node is 37 % higher on 0.20.2 than
  on the copy of 0.18.1.
- Negative / trade-offs: 0.20 rejects an answer with an INTEGER or Unsigned32 out of its range,
  which 0.18 truncated. A walk rejects a NULL and an SNMPv1 Counter64 that 0.18 passed on. A device
  that sends them loses the answer, and `proto-snmp` cannot translate it back.
- Negative / trade-offs: the socketless processor leaves the source of an answer to its caller.
  `proto-snmp` therefore depends on `nix` for the packet information of the trap socket, on Linux.
  The discovery solution inherits that dependency.
- Negative / trade-offs: on platforms other than Linux, the trap receiver answers from the source
  the kernel picks.
- Negative / trade-offs: an Inform whose response exceeds the `msgMaxSize` of its sender is not
  taken and not answered, where 0.18 took it.
- Negative / trade-offs: 0.20 has no tolerant check of a notification's first two bindings. A v2c
  or v3 trap that carries its uptime and trap OID under other names, with no snmpTrapOID.0 among
  its bindings, is dropped, where 0.18 took it. A trap without a usable sysUpTime.0, which 0.18
  dropped, is taken with uptime 0.
- Negative / trade-offs: a patch of async-snmp under a source other than crates.io fails clause 2
  too, although cargo would not apply it to the crates.io dependency.
- Negative / trade-offs: async-snmp is before 1.0. A later move may break the interface again.
- Follow-ups: the move of the protocol crates to a repository of their own; the discovery
  solution's move off the patch entry.

## Enforcement

- `des_and_3des_answers_with_a_whole_padding_block_are_read` in
  `crates/proto-snmp/tests/des_padding.rs` is the test of clause 9, and holds clause 3. It decodes
  an answer whose DES padding is a whole block and fails when it is dropped.
- `des_and_3des_answers_with_a_whole_padding_block_are_read` in
  `crates/imedge-adapter-snmp/tests/des_padding.rs` holds clause 3 through the adapter.
- `scripts/check-outside-consumer.sh` holds clauses 8 and 10. It builds the protocol crates in an
  outside workspace by the entry the README states and runs the test of clause 9 there.
- `a_copy_a_patch_or_an_older_release_of_async_snmp_is_found` in
  `crates/imedge-node/tests/architecture.rs` holds clauses 1 and 2. It fails when Cargo.lock names
  another source than crates.io for async-snmp, or a version below 0.20.2. It fails when any table
  of `[patch]` in `Cargo.toml` holds an entry of async-snmp, by its key or by `package`. It fails
  when `vendor/` exists.
- `no_other_socket_takes_a_port_of_the_adapter_and_a_get_through_it_is_answered` in
  `crates/imedge-adapter-snmp/tests/sockets.rs` holds clause 5 for the client sockets. On the port
  of each client socket that `proto-snmp` binds for the adapter's collector, it binds two
  dual-stack UDP sockets: one with `SO_REUSEADDR`, and one with `SO_REUSEADDR` and
  `SO_REUSEPORT`. It requires each such bind to fail, and a get through the adapter to be answered.
- `no_other_socket_shares_the_port_of_the_passed_trap_socket` in
  `crates/imedge-adapter-systemd/tests/activation.rs` holds clause 6. A stand-in for systemd
  passes a UDP socket named `traps` bound with `SO_REUSEADDR`. After the take, the test requires
  the option off and a dual-stack bind with the option on the port to fail with `EADDRINUSE`.
- The tests of the trap receiver in `crates/imedge-adapter-snmp/tests/traps.rs` and
  `crates/proto-snmp/tests/traps.rs` hold clause 7. They receive on the socket they hand the
  receiver, and an Inform the caller refuses or cannot queue stays unacknowledged.
- Two tests in `crates/proto-snmp/tests/traps.rs` hold the reply source of clause 7 on Linux:
  `a_receiver_on_the_ipv4_wildcard_answers_from_the_address_the_inform_reached` and
  `a_receiver_on_the_dual_stack_wildcard_answers_from_the_address_the_inform_reached`. An Inform
  to 127.0.0.2 is answered from it, and one to the broadcast address from a unicast address.

Each of these tests and the script cites this ADR with `Verifies:`.

**Not mechanically decidable:** these parts, since no test of this workspace can reach them:

- a failure to clear the option on the trap socket cannot be caused from outside the process. The
  review checks that path of clause 6 by reading;
- the socket of discovery binds for IPv4 alone and only for a sweep. No test reaches it. That it
  sets neither option is review;
- that the trap receiver binds no socket of its own (clause 7) beyond what the tests observe is
  review;
- clause 4 concerns later releases; the review of each move holds it.
