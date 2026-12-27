# Two helpers of the tests pick a port before the program binds it

**Observed.** `free_endpoints` of `crates/imedge-adapter-snmp/tests/common/mod.rs` binds
`127.0.0.1:0` once per endpoint, reads the ports, and drops the sockets, and only then does snmpsim
bind them. `free_port` of `crates/imedge-adapter-icinga/tests/icinga2.rs` does the same for TCP
before `icinga2` binds the port. A test that runs at the same time can take a port in between, and
the program then fails to start. The traps tests of the node had the same gap, which the change that
bound port 0 there closed on 2026-12-27; a search of the tests for the class found these two.

**Where.** `free_endpoints` and its callers: `credentials.rs`, `des_padding.rs`, `simulator.rs`,
and `throughput.rs` under `crates/imedge-adapter-snmp/tests/`. `free_port` and its two callers in
`crates/imedge-adapter-icinga/tests/icinga2.rs`, which is ignored and runs on a human's
instruction.

**What decides it.** Whether each program can bind port 0 and report the port it got, or take a
socket the test bound; where neither works, the test retries the start on a bind that fails.
