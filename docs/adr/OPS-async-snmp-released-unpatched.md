# OPS-async-snmp-released-unpatched: async-snmp is built from its release on crates.io with no patch under any table, and the SNMP sockets keep SO_REUSEADDR off

- **Status:** 🟢 accepted
- **Date:** 2027-01-01
- **Deciders:** Project maintainer
- **Applies to:** `vendor/`, the `[patch]` tables and the `exclude` entry of `Cargo.toml`, the async-snmp entry of `Cargo.lock`, the SNMP protocol crate `crates/proto-snmp/` with its README and its test of the padding, the dependency entry by which a workspace outside this repository builds it, `scripts/check-outside-consumer.sh`, every UDP socket that `proto-snmp` or `imedge-adapter-snmp` binds or takes, and the option `SO_REUSEADDR` on the trap socket that `passed_udp_socket` of `imedge-adapter-systemd` takes
- **Supersedes:** [OPS-async-snmp-from-its-release](OPS-async-snmp-from-its-release.md)

## Context

[OPS-one-crate-per-port §1](OPS-one-crate-per-port.md) chose `async-snmp` from crates.io for the
SNMP port of G-2. Up to 2026-12-30 the workspace built it from a patched copy of its release
0.18.1 under `vendor/async-snmp/`, with three local changes:

- DES and 3DES accepted a whole block of padding after the scoped PDU, as pysnmp pads;
- the trap receiver took the socket systemd passes;
- client sockets were bound without `SO_REUSEADDR`, since an ephemeral bind with the option may
  share a port with another socket, which then receives the answers.

The release 0.20.2 of 2026-12-27 made all three unneeded. The package on crates.io, built from
the tag `v0.20.2` (`49026fb`), shows:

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

Since 2026-12-30 the workspace builds `proto-snmp` on 0.20.2 from crates.io, and `vendor/` is
gone. The throughput of Q-1 was measured again before that move merged: the CPU per 1,000 targets
rose from 0.035 to 0.048, and the maintainer accepted it.

The decision that moved the workspace to the release forbade a patch entry of async-snmp only
under `[patch.crates-io]`. Cargo applies a patch of crates.io under more keys. On cargo 1.100.0,
on 2026-12-31, it applied a patch under the URL of the index of crates.io, also with `.git`, a
trailing `/`, `http`, or other letter case, and a patch under another key that names the crate by
`package`. It did not apply one under the sparse URL `sparse+https://index.crates.io/`. Since then
the test of the release reads every table of `[patch]`.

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
- `.cargo/config.toml`: a patch there changes the source that Cargo.lock names, which clause 1
  catches. A source replacement there keeps crates.io in the lock and is left to review;
- the TCP sockets of the workspace.

## Latitude

- Clause 3 may be met by the default decode configuration of the release or by a configuration
  that names the option. Either needs no ADR.
- The test of clause 9 may build its answer with items of the release or by hand. Either needs no
  ADR, as long as it needs no dev-dependency.

## Alternatives considered

- **Forbid a patch entry only under `[patch.crates-io]`.** The wording of the decision this one
  supersedes. Rejected: cargo applies a patch of crates.io under other keys too, and the test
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
- **Stay on the copy of 0.18.1, with its three changes.** The workspace did so up to 2026-12-30,
  since no release held the three changes until 0.20.2. Every fix upstream after 0.18.1 stays out,
  among them the replies heard during the backoff of a retry and the limits of `msgMaxSize`. The
  protocol crates stay unpublishable, and every consumer keeps the patch entry. The gap to the
  release grows with each release.
- **Move to 0.19.1, which takes a configured socket already.** It still lacks the whole block of
  padding of DES and 3DES, and the bind without the option. The copy would stay for two changes.
- **Move after the protocol crates leave this repository.** The new repository would start with
  the copy and the patch entry. Its first release could not be published. The tests that hold the
  sockets, the traps, and the simulator walks would stay here, and a defect of the move would show
  only when this workspace takes the crate up.
- **A fork of async-snmp on crates.io.** It would let the crates be published without the
  release. The release has made it unneeded.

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
- The measurements of `SO_REUSEADDR` on Linux of 2026-12-12: an ephemeral bind with the option
  shares its port with another socket bound with it.

## Consequences

- Positive: a consumer builds the protocol crates by one dependency entry, with no patch entry.
- Positive: the outside consumer check needs no crate the build lacks, and runs in `nuc gate`.
- Positive: a patch of async-snmp fails the test under any key, whichever spelling cargo takes.
- Negative / trade-offs: in `nuc gate` the outside consumer check builds `HEAD`, not the working
  tree, and each run leaves a checkout of about 33 MB in Cargo's git cache.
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
