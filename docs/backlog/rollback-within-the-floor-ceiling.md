# A rollback within a minute may hide the PHP node's first entries from the hub

**Observed.** A position of the Rust node's change stream may lie up to `FLOOR_AHEAD_MS`
(60 s) ahead of the clock. When a rollback to the PHP node finishes while the hub's position
still lies ahead of the clock, the PHP node's first `XADD` takes a position below it, and the hub
skips that entry. This needs a rollback within a minute of a position set ahead. Neither the
runbook nor the rollback script mentions it. Found by the whole-branch store review of 2026-11-27
(lesser 8).

**Where.** `crates/imedge-adapter-store/src/lib.rs` (`FLOOR_AHEAD_MS`),
`packaging/imedge-rollback-php.sh`, and README step 4 of the switch.
