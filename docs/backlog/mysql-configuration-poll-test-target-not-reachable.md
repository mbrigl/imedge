# The test of the edge nodes polling from the database saw a target unreachable after 90 s

**Observed.** On 2026-12-10 a run of `scripts/check-all.sh` on `feat/revision-2026-12-10`, whose
change touched no Rust file (a sensor under `scripts/` and documents), failed
`the_edge_nodes_poll_their_targets_from_the_database_and_keep_no_secret` of
`crates/imedge-hub/tests/mysql_configuration.rs` (`-p imedge-hub --test mysql_configuration`,
feature `mysql`) with "target …7a01 is not reachable after 90s". The log of edge node `edge-a`
said "the poll of slot 7 still runs". The next run of `check-all.sh` on the same tree, about
twenty minutes later, passed it. Other sessions ran `cargo` on the machine at the time.

A flaky test is a defect ([`AGENTS.md` §5](../../AGENTS.md#5-quality-bar--definition-of-done)).
Not yet known: whether a poll that hangs holds its slot past the test's 90 s, or whether the test
waits on the clock where an event of the node's would order it (convention *A test orders by
events, not by the clock*).

**Where.** `crates/imedge-hub/tests/mysql_configuration.rs` (the test at line 393), the edge
node's polling of targets read from the hub's MySQL configuration.
