# The Icinga 2 test picks its API port before Icinga 2 binds it

**Observed.** `free_port` of `crates/imedge-adapter-icinga/tests/icinga2.rs` binds `127.0.0.1:0`,
reads the port, and drops the listener, and only then does `icinga2` bind the port for its
`ApiListener`. A test that runs at the same time can take the port in between. The other tests with
the same gap bind port 0 or start again since 2026-12-27; this one was left, as `icinga2` is not
installed in the Dev Container, so no fix could be seen to work. Icinga 2's
`lib/remote/apilistener.cpp` (master) exits with `EXIT_FAILURE` where `AddListener` fails, and logs
`Started new listener on '[<address>]:<port>'` with the port it bound. The test is ignored and runs
on a human's instruction.

**Where.** `free_port`, `start`, and the two tests that call them in
`crates/imedge-adapter-icinga/tests/icinga2.rs`.

**What decides it.** Whether the Icinga 2 version the test runs binds `bind_port = 0` and logs the
port it got, as master does; where it does, the test reads the port from that line, and otherwise it
starts Icinga 2 again on a bind that fails.
