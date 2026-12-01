# The scenario test binds a port it freed ten seconds before

**Observed.** `crates/imedge-node/tests/scenarios.rs` binds `127.0.0.1:0`, drops the listener,
and keeps the port number as the target of a TCP scenario. Ten seconds later it binds that port
again with `TcpListener::bind(target).unwrap()`. Another process may take the freed ephemeral
port in between. The test then panics with `AddrInUse`. If the node's first probe finds that
other process listening, its first value is "reachable", which raises no event, and the test
fails with "no event within 30 s". The test runs four times in each `scripts/check-build.sh`,
once per role build. A search of 2026-12-01 found it while hunting a failure it may or may not
have caused (`docs/backlog/pre-push-checks-red-once-without-a-log.md`); 216 runs under load and
3 runs starved on one processor did not reproduce it.

**Where.** `crates/imedge-node/tests/scenarios.rs` (the bind of the target port and the second
bind before the deadline). `crates/imedge-adapter-tcp/src/lib.rs` uses the same freed-port
pattern in its tests.

**Options for the maintainer.**

- Keep the port bound for the whole test, and make the scenario read it as refused first, e.g. a
  listener whose backlog the test fills, or a scenario check the test can switch.
- Retry the second bind for a bounded time and name the port's holder when it stays taken, so
  that a failure says why.
