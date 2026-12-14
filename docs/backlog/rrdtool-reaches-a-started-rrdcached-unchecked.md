# rrdtool reaches the socket of an rrdcached without a check of its peer

**Observed.** SEC-root-checks-helper-peers has the RRD adapter check the peer of each connection
to the socket of an rrdcached it started: the peer must be the child it started. rrdtool connects
to such sockets itself, and nothing checks its peer. There are two cases:

- `Rrdtool::run` of `crates/imedge-adapter-rrd/src/rrdtool.rs` runs rrdtool for the graphs and
  exports of the management API, with `RRDCACHED_ADDRESS` set to the socket of the store. Where
  the store started its rrdcached, this is the gap that the ADR names under *Out of scope*.
- `RrdFileReader::flush` of `crates/imedge-adapter-rrd/src/files.rs` runs `rrdtool flushcached
  --daemon` on the socket of the Rust hub's rrdcached, for `imedge-hub compare`
  (`crates/imedge-hub/src/compare.rs`). That rrdcached belongs to the hub's service; `compare` did
  not start it. So the ADR does not cover it at all: the adapter of `compare` knows no child to
  check the peer against.

A process that listens on the socket in place of rrdcached answers rrdtool in its place. It can
hand rrdtool a wrong answer, or make it wait.

Why the gap is small, and where that holds by documentation alone:

- The node and the hub run rrdtool inside their services, as the service user `imedge` or
  `imedge-hub` (`User=` of `packaging/imedge.service`, `packaging/imedge-hub.service`, and
  `packaging/imedge-hub-compare.service`). The README and chapter 6 of the manual have the
  operator run `imedge-hub compare` by hand with `runuser -u imedge-hub`. Nothing refuses a run of
  `imedge-hub compare` as root.
- Run as the service user, the process that could stand in for rrdcached runs as the same user,
  which owns the socket's directory. It gains no right that rrdtool holds and it lacks.
- Run as root by hand, rrdtool sends a flush to whatever listens on the hub's socket, as root.
  The answer it reads decides no write of root's: `flushcached` reports success or an error.
- The migration, which runs as root, runs no rrdtool.

The maintainer decided on 2026-12-13 (D40) to record it here.

**Where.** `crates/imedge-adapter-rrd/src/rrdtool.rs` (`RRDCACHED_ADDRESS`),
`crates/imedge-adapter-rrd/src/files.rs` (`flush`), `crates/imedge-hub/src/compare.rs`, and
`docs/adr/SEC-root-checks-helper-peers.md`.

**Next.** Options for the maintainer:

- for `Rrdtool::run`, have the adapter flush a file over its own checked connection, as
  `Store::flush` does, and run rrdtool without `RRDCACHED_ADDRESS`, on the files once flushed;
- for `RrdFileReader::flush`, refuse `imedge-hub compare` run as root, or check that the peer of
  the hub's socket runs as the hub's service user;
- or keep it: rrdtool is documented to run as the service user, and its peer could then only be
  a process of that user.
