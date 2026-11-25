# A stopped node leaves the rrdcached of its metric store running

**Observed.** A Rust node stopped with SIGTERM logs `imedge: stopped` and exits, but the
rrdcached it started for its metric store keeps running. The next start of the node fails with
`an rrdcached already answers on <store>/rrdcached/rrdcached.sock` until that rrdcached is
stopped by hand. `Daemon` in `crates/imedge-adapter-rrd/src/daemon.rs` stops its rrdcached when
it is dropped, but the store that holds it is still shared with other threads when `run` returns,
so its destructor never runs.

**Where.** `crates/imedge-node/src/main.rs` (`run_node`), `composition::run`, and `Daemon` in
`crates/imedge-adapter-rrd/src/daemon.rs`. Seen twice in the live run of ticket 32 (2026-11-25),
outside systemd.

**Why it matters.** Under systemd, `imedge.service` sets `KillMode=control-group`, the default,
explicitly with a comment that names this entry, so the leftover rrdcached stops with the node
and a host is not affected. A node started by hand, by
the harness scripts of the Dev Container, or by another supervisor cannot be restarted until the
leftover rrdcached is stopped.
