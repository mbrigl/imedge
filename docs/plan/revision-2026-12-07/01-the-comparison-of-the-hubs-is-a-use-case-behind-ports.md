# Ticket: The comparison of the two hubs is a use case of the application crate behind ports

## What to build

`imedge-hub compare` holds the PHP hub against the Rust hub in shadow operation. Its logic lies in
`crates/imedge-hub/src/compare.rs`, about 2,450 lines of the hub's composition crate: the reading
of both stores, the settling of a lag, the known differences, the drift of the assignments, and
the comparison of RRD series. It runs `rrdtool` itself (`rrdtool`, `flush`, `last`, `fetch`, near
line 1100), beside `imedge-adapter-rrd`, which runs `rrdtool` for the edge node.

The design revision of 2026-12-07 found this shape behind the cost of ticket 21 of the hub, which
needed five rounds of review:

- `rrdtool fetch` ran without flushing rrdcached first, so unwritten values showed as differences
  (review 1);
- the fake store `Scripted` never reached the path that is real in SQLite mode (review 4);
- the edge-store refusal rested on a column no writer sets, and no test with a fake of the store
  could show it (reviews 3 and 4).

The proposed [ARC-composition-roots-only-wire](../../adr/ARC-composition-roots-only-wire.md)
decides that a composition root holds no use case and starts no process outside its tests. This
ticket moves the comparison:

- the comparison becomes a use case of `imedge-app`, with its report, its settling, and its known
  differences, tested with fakes of its ports;
- the reading of RRD series, the last update of a file, and the flush of rrdcached become a port
  that `imedge-adapter-rrd` implements, so `compare.rs` runs no `rrdtool`;
- `compare.rs` keeps the command line, the reading of the configuration, and the writing of the
  report files.

The behaviour stays as it is. `tests/compare.rs` and `crates/imedge-contract-tests/shadow-hub.py`
are the suite that pins it, and they pass unchanged.

## Acceptance criteria

- [ ] Given the tree after the change, when `crates/imedge-hub/src/compare.rs` is searched, then
      it holds no `std::process::Command` and no comparison of rows, assignments, or series.
- [ ] Given the use case in `imedge-app` and fakes of its ports, when a pair of RRD files differs
      beyond the tolerance, has an empty period, or lags behind its rrdcached, then its tests
      report each case as `tests/compare.rs` reports it today.
- [ ] Given the RRD port of `imedge-adapter-rrd`, when a series is read from a file whose
      rrdcached holds unwritten values, then the adapter flushes the file before it reads, and a
      test against a real rrdcached shows it.
- [ ] Given the suite of the hub before the change, when it runs after the change, then
      `tests/compare.rs` passes with no test removed or weakened, and `scripts/check-all.sh` is
      green.

## Read first

- Touches: `crates/imedge-hub/src/compare.rs`, `crates/imedge-hub/tests/compare.rs` (read; it must
  pass unchanged), `crates/imedge-app/src/` (a module of the comparison and its ports in
  `ports.rs`), `crates/imedge-adapter-rrd/src/`, `docs/ARCHITECTURE.md`
- [ARC-composition-roots-only-wire](../../adr/ARC-composition-roots-only-wire.md), proposed: read
  it whole.
- `docs/CONVENTIONS.md`: "A fake keeps the rules the criterion rests on", "Absence is no answer".
- The README's runbook *Shadow operation of the hub*.

## Blocked by

- None (can start immediately)

## Mode

with the human: the ticket implements a proposed ADR, which the maintainer reviews before code is
built on it (NUC-decisions-are-proposed-then-accepted §4). Once the maintainer has accepted the
ADR in substance, the ticket may run unattended: the old suite decides it, a wrong result costs one
revert, and the session hands off after two red runs of `scripts/check-all.sh` it cannot explain.
