# Tests pick a port before the program binds it

**Observed.** `free_endpoints` of `crates/imedge-adapter-snmp/tests/common/mod.rs` binds
`127.0.0.1:0` once per endpoint, reads the ports, and drops the sockets, and only then does snmpsim
bind them. `free_port` of `crates/imedge-adapter-icinga/tests/icinga2.rs` does the same for TCP
before `icinga2` binds the port. A test that runs at the same time can take a port in between, and
the program then fails to start. The traps tests of the node had the same gap, which the change that
bound port 0 there closed on 2026-12-27; a search of `crates/*/tests` for sockets bound to
`127.0.0.1:0` and dropped before a program binds their port found these.

**Where.** `free_endpoints` and its callers: `credentials.rs`, `des_padding.rs`, `simulator.rs`, and
`throughput.rs` under `crates/imedge-adapter-snmp/tests/`. `free_port` and its two callers in
`crates/imedge-adapter-icinga/tests/icinga2.rs`, which is ignored and runs on a human's instruction.
`run_activated` of `crates/imedge-adapter-systemd/tests/activation.rs`; the listener of
`crates/imedge-node/tests/service.rs` (line 195) and of `crates/imedge-node/tests/peer_links.rs`
(line 928); and the endpoints of `Agent` in `crates/imedge-hub/tests/common/processes.rs`.

**What decides it.** Whether each program can bind port 0 and report the port it got, or take a
socket the test bound; where neither works, the test retries the start on a bind that fails.
