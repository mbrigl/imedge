# The traps test of the node picks its port before it binds it

**Observed.** The test `a_node_receives_traps_on_the_socket_systemd_passes_and_binds_none_itself` of
`crates/imedge-node/tests/traps.rs` takes a free UDP port by `free_udp()`, which binds
`127.0.0.1:0`, reads the port, and drops the socket. Only then does the Python stand-in of systemd,
`SOCKET_ACTIVATION`, bind that port and pass it to the node as file descriptor 3. A test that runs
at the same time can take the port in between: the stand-in then fails with "Address already in
use", the node never logs "listening for traps on … from systemd", and the test fails after 30
seconds. It failed so in the pre-push gate of the branch chore/drop-install-check-table on
2026-12-27, whose change touched no Rust code, and passed on the next run. The test
`a_node_following_the_php_hub_keeps_its_traps_and_offers_none_over_the_peer_link`, whose node binds
the port itself, takes its port by `free_udp()` as well.

**Where.** `crates/imedge-node/tests/traps.rs` (`free_udp`, `SOCKET_ACTIVATION`, and the two tests
that call `free_udp`). Other tests that bind `127.0.0.1:0` were not read for the same gap:
`grep -rl '127.0.0.1:0' crates/*/tests` lists 29 files besides this one on 2026-12-27, and which of
them drop the socket before something else binds its port is not known.

**What decides it.** Whether the test can keep the socket it binds: the stand-in inherits a socket
the test bound itself, at file descriptor 3, instead of a port number, so that no other process can
take the port between the two binds. Where a test needs a port it does not bind, it retries the
start on a bind that fails.
