# The hub in MySQL mode has no Icinga ingest, no forwarding of traps, and no backup

**Observed.** Ticket 16 of the hub built the MySQL mode with the admin socket and the hub link
alone. The configuration refuses `[icinga]` in MySQL mode, beside `[rest]`, which
API-versioned-rest-management §26 keeps off; the hub link takes no trap stream of an edge node
there, and a running hub in MySQL mode answers `imedge-hub backup` that it writes no backup, the
central database being its server's to back up; without a running hub the command finds no
`inventory.db` and refuses. The hub's CA and token file lie in the state directory as in SQLite
mode. No ADR and no ticket of the hub plan says whether a hub in MySQL mode ingests Icinga
performance data, forwards traps to Icinga, or backs up its state directory; tickets 17 and 18
built the change streams and the configuration, and the plan's ticket 19 builds Icinga Web 2 on
the local socket. The human
decides whether these come to the MySQL mode, or the spec says they stay with SQLite mode.

**Where.** `crates/imedge-hub/src/config.rs` (`StoreSection::check`, the refusals `MysqlIcinga`
and `MysqlRest`), `crates/imedge-hub/src/mysql.rs` (the traps handed to the hub link as none),
and `back_up` of `crates/imedge-adapter-php-mysql/src/lib.rs`.
