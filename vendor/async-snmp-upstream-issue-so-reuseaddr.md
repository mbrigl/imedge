# Note: async-snmp binds its UDP client sockets with SO_REUSEADDR

The third local change of `vendor/async-snmp/`, and the subject of an upstream report the
maintainer files when they choose. This note records what the change does and why. It is not the
report.

## What the change does

`UdpTransportBuilder::build` in `src/transport/udp.rs` passes `false` instead of `true` to
`bind_udp_socket` in `src/util.rs`, so the client sockets of async-snmp 0.18.1 are bound without
`SO_REUSEADDR`. The listening sockets of the agent and the notification receiver already bound
without it. The comment of `bind_udp_socket` says that this copy binds no socket outside its unit
tests with the option.

## Why

On Linux, an ephemeral bind of a UDP socket with `SO_REUSEADDR` may be handed a port that another
socket with the option already holds. Unicast datagrams to that port then reach the socket bound
later. A client whose port is shared so sends its requests, and the answers go to the other
socket: the client sees only timeouts, and the other socket receives the answers, which for
SNMPv1, v2c, and SNMPv3 without privacy carry the community or the data in plain text. A UDP
socket keeps no state after its close, so a client that binds port 0 gains nothing from the
option. A socket without the option refuses such a shared bind with `EADDRINUSE`.

The upstream comment at the option already says that it "allows another process to bind the same
port and steal traffic". Releases 0.19.1 and later still bind client sockets with it, and offer
`UdpEndpointBuilder::from_socket` for a socket the caller bound.

The decision is
[OPS-snmp-client-sockets-without-reuseaddr](../docs/adr/OPS-snmp-client-sockets-without-reuseaddr.md);
`no_other_socket_takes_a_port_of_the_adapter_and_a_get_through_it_is_answered` in
`crates/imedge-adapter-snmp/tests/sockets.rs` holds it. The patch goes once a release binds client
sockets without the option, or once the adapter hands its own sockets to a release that takes
them.
