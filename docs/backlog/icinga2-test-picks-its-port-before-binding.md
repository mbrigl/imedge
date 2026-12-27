# The Icinga 2 test picks its API port before Icinga 2 binds it

**Observed.** `free_port` of `crates/imedge-adapter-icinga/tests/icinga2.rs` binds `127.0.0.1:0`,
reads the port, and drops the listener, and only then does `icinga2` bind the port for its
`ApiListener`. A test that runs at the same time can take the port in between. The other tests
with the same gap bind port 0 or start again since 2026-12-27; this one was left, as `icinga2` is
not installed in the Dev Container, so what it does on a taken port was not seen: whether it exits,
or runs on without its API, as snmpsim runs on without the endpoint it could not bind. The test is
ignored and runs on a human's instruction.

**Where.** `free_port`, `start`, and the two tests that call them in
`crates/imedge-adapter-icinga/tests/icinga2.rs`.

**What decides it.** What `icinga2 daemon` does when its `bind_port` is taken: where it exits,
the test starts it again on another port; where it runs on, the test reads the port it bound, or
binds port 0 and reads it from /proc as the snmpsim agents of the tests do.
