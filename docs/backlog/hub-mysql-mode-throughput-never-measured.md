# The hub's figures of Q-1 and Q-6 in MySQL mode were never measured

**Observed.** Ticket 17 of the hub, "the hub in MySQL mode writes the change streams as the PHP
hub does", asked in its ninth criterion for a measurement in MySQL mode. The harness of ticket 05
was to measure the Rust hub back to back with the PHP hub in one quiet window:

- at least the PHP figure of changes per second in the central database (Q-1);
- 100 change sources at 1,000 changes per second within the bounds of 10 s, and of 2 s within
  60 s (Q-6);
- the server's values of `innodb_flush_log_at_trx_commit`, `sync_binlog`, and the binary log.

The maintainer was to run and judge it. Nobody ran it, and the ticket closed with the criterion
open; the ticket file stands in the history (`docs/plan/hub/17-change-streams-into-mysql.md`). Its
review named a cost the figure would show: the MySQL adapter spends three round trips per entry
(`SAVEPOINT`, the statement, `RELEASE`) where the PHP hub spends one.

The only figures of record are of SQLite mode. They come from the recorded window of 2026-12-01
(boot `52c51372`), the PHP node's ingest alone and the Rust hub at the commit "fix(bench): each
change source links from a loopback address of its own", which `bc9847e6` of ticket 05 of the hub
folds in, run back to back:

- the Rust hub stored 37,595 changes per second, limited by the CPU, against 21,520 of the PHP
  node, which no resource limited;
- 100 nodes at 1,000 changes per second for 600 s kept the lag at most 0.107 s.

`bench/test_analysis.py` keeps these reports as `RECORDED_HUB`, `RECORDED_PHP`, and
`RECORDED_LOAD`. No other tracked file records a figure of the hub.

Since 2026-12-26, `scripts/bench-baseline.sh` hands `--hub-store` and `--hub-log-bin` to the
harness, so the measurement needs no call of `bench/baseline.py` by hand.

**Where.** `bench/baseline.py` (`run --node hub --hub-store mysql`), `scripts/bench-baseline.sh`
(`--node hub --hub-store mysql`, with `--hub-log-bin` for the binary log),
`crates/imedge-adapter-php-mysql/src/streams.rs` (the savepoint per entry), Q-1, Q-6.

**Next.** Run the harness with `--node hub --hub-store mysql` against a run of the PHP node's
ingest alone in one quiet window, and record both figures where the project keeps its benchmark
results. The maintainer runs and judges it.
