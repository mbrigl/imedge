# No test asserts that a hub in MySQL mode reads no trap stream and writes no backup

**Observed.** The proposed DAT-mysql-mode-ends-with-rest, clause 9, says that a hub in MySQL mode
reads no trap stream of an edge node and that its backup command writes no backup. The code does
both: `crates/imedge-hub/src/mysql.rs` hands the hub link no forwarding of traps, and `back_up` of
`crates/imedge-adapter-php-mysql/src/lib.rs` refuses, naming the database. No test asserts either.
The ADR's *Enforcement* names both tests. They must cite the ADR before its acceptance
(NUC-decisions-cite-tests §3).

**Where.** `crates/imedge-hub/src/mysql.rs`; `back_up` of
`crates/imedge-adapter-php-mysql/src/lib.rs`; the tests of the hub in MySQL mode,
`crates/imedge-hub/tests/mysql.rs`.
