# A test of the compat adapter connects before its server listens

**Observed.** The CI run of pull request 48 failed once on
`a_target_that_gives_no_answer_fails_as_the_php_nodes_timeout` of
`crates/imedge-adapter-compat/tests/hub.rs` with `ConnectionRefused`, at the `connect` of `ask`.
The pull request did not touch the crate, and the rerun of the same commit passed. The helper of
the test spawns the server and waits only until the socket file exists. The `UnixListener::bind`
of std calls bind(2) and then listen(2), and the file exists from bind(2) on. A connect between
the two calls is refused.

**Where.** `crates/imedge-adapter-compat/tests/hub.rs`, the helper `serving` (the loop on
`socket.exists()`, near line 282) and `ask` (near line 302);
`crates/imedge-adapter-compat/src/lib.rs`, `bind` (near line 436).

**Next.** Wait until a connect succeeds, or until the server says it listens, instead of the
file; or retry the connect for a bounded time. The window is a few microseconds, so a loop
rarely shows it: a sleep put between the two calls in a test build, or the fix taken as a pin.
