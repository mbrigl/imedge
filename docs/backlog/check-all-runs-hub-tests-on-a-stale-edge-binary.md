# check-all ran the hub's tests on an edge binary older than a source it builds from

**Observed.** On 2026-12-09 a run of `scripts/check-all.sh` on `feat/backlog-important` at
b56f7aac failed the step "Tests of each role". Two tests of
`crates/imedge-hub/tests/local_socket.rs` panicked,
`a_stored_target_reaches_its_edge_node_within_5_seconds_of_the_ship_call` and
`the_contract_suite_passes_on_the_hubs_local_socket`. Both panicked in the guard of
`crates/imedge-hub/tests/common/mod.rs`: `target/debug/imedge` was older than
`crates/imedge-adapter-php-hub/src/link.rs`. The only change to that file since the run before,
which passed, was a doc comment, and a rebase had given it a new mtime. In the failing run, the
step "Build" (`cargo build --workspace --locked`) and the role step `cargo test -p imedge-node
--no-run` each printed "Compiling imedge-node", yet `target/debug/imedge` kept its mtime of the
run before. The role step put its executables under `target/debug/build/imedge-node/<hash>/out/`.
A `cargo build -p imedge-node` right after replaced `target/debug/imedge`, with another size
(194,676,976 bytes before, 218,316,976 after). The next run of
`scripts/check-all.sh`, at cf223a4f, failed the same two tests the same way: its build put the
binary of 194,676,976 bytes with the mtime of the first run back in place. So the failure repeats
and is no flake: cargo holds the workspace build's edge binary fresh, while the guard reads the
newer mtime that a rebase gave a source whose content it did not change. Why cargo holds it fresh
is not confirmed. Feature unification of the workspace build and the separate build directory of
this cargo are suspects.

**Where.** The guard in `crates/imedge-hub/tests/common/mod.rs` and `edge_crates`, which read
the mtime of `target/debug/imedge`; the steps "Build" and "Tests of each role" of
`scripts/check-build.sh`, which never build the edge binary by `cargo build -p imedge-node`
before the hub's role tests.
