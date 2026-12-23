# Vendored crates

## async-snmp 0.18.1

[`async-snmp/`](async-snmp/) is the package async-snmp 0.18.1 as crates.io publishes it, from
[lukeod/async-snmp](https://github.com/lukeod/async-snmp) at commit
`170eacabe83015f09f6e18e4e5cd26bdf2296d0b` (its `.cargo_vcs_info.json`). It is redistributed under
the MIT License or the Apache License 2.0, at the choice of the recipient, whose texts stand in
[`LICENSE-MIT`](async-snmp/LICENSE-MIT) and [`LICENSE-APACHE`](async-snmp/LICENSE-APACHE) beside
it. Its authors do not endorse this project.

The workspace builds it through `[patch.crates-io]` in place of the release
([OPS-async-snmp-patched-locally](../docs/adr/OPS-async-snmp-patched-locally.md)). Three changes
differ from the release, each marked by comments that begin `Local patch of imedge-rs`:

- `decode_scoped_pdu` in `src/message/v3.rs` accepts up to 8 octets of DES and 3DES padding after
  the decrypted scoped PDU instead of 7, so an answer padded with a whole block is read;
  - the unit test `scoped_pdu_suffix_rules_match_privacy_protocols` holds the new limit, and
    `des_family_accepts_a_whole_padding_block` tests every padding from 1 to 8 octets;
- `NotificationReceiverBuilder::socket` in `src/notification/mod.rs` hands `build` a UDP socket
  the caller bound, which it takes instead of binding one
  ([OPS-trap-socket-passed-by-systemd](../docs/adr/OPS-trap-socket-passed-by-systemd.md)), so
  that the receiver of traps keeps one socket, the one systemd passes the node among them;
  - `snmpv3_traps_reach_the_same_address_once_the_targets_name_their_user` in
    `crates/imedge-adapter-snmp/tests/traps.rs` tests it; the copy has no unit test of its own
    for it;
- `UdpTransportBuilder::build` in `src/transport/udp.rs` binds its socket without
  `SO_REUSEADDR`, and the comment of `bind_udp_socket` in `src/util.rs` says that this copy binds
  no socket with it
  ([OPS-snmp-client-sockets-without-reuseaddr](../docs/adr/OPS-snmp-client-sockets-without-reuseaddr.md)),
  so that no other socket shares a port of the adapter's client sockets and receives their
  answers; it covers the agent's sender of notifications too, which binds through
  `UdpTransport::bind`;
  - `no_other_socket_takes_a_port_of_the_adapter_and_a_get_through_it_is_answered` in
    `crates/imedge-adapter-snmp/tests/sockets.rs` tests it; the copy has no unit test of its own
    for it.

The structural test `proto_snmp_names_each_local_change_of_async_snmp` of
`crates/imedge-node/tests/architecture.rs` reads this list by its lines: each item opens with
``- `<function>` in `<file>` ``, an indented line belongs to the item above it, and a blank line
ends the list. It fails where the `NOTICE.md` or the `README.md` of `crates/proto-snmp` does not
name the function of an item in backquotes, and where a file of the copy holds a comment
`Local patch of imedge-rs` that no item names. Its companion
`a_local_change_of_async_snmp_that_proto_snmp_does_not_name_is_found` holds the cases of that
reading in a table.

Two parts of the package are left out, which no build of the workspace reads:

- `CHANGELOG.md`, whose lines are wider than the documentation checks allow;
- `tests/containers/`, the image of net-snmp for upstream's interoperability test.

The first change goes once a release of async-snmp accepts a whole block of padding, the second
once a release takes a socket the caller bound, and the third once a release binds client sockets
without `SO_REUSEADDR`, or once the adapter hands its own sockets to a release that takes them.
The copy goes with the last of them. The draft of the upstream issue of the first change, with
its patch, stands in [`async-snmp-upstream-issue.md`](async-snmp-upstream-issue.md); the note on
the third, what it changes and why, in
[`async-snmp-upstream-issue-so-reuseaddr.md`](async-snmp-upstream-issue-so-reuseaddr.md). The
maintainer decides whether and when to send the reports.
