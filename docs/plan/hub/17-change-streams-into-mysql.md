# Ticket: The hub in MySQL mode writes the change streams as the PHP hub does, and Icinga Web 2 shows them

## What to build

An operator's Rust edge nodes send their inventory changes over the hub link to the Rust hub in
MySQL mode, and the central database holds the same rows as a PHP hub writes for the same records
(G-4). The ingest use case of `docs/plan/hub/04-change-streams-over-the-hub-link.md` writes through
the MySQL adapter. The adapter translates each record into the row of its table, with the PHP hub's
value conversions and checksums and its rules for create, update, and delete, from the source the
ADR of decision 5 of the spec places,
[ARC-php-schema-in-shared-crate §2, §7](../../adr/ARC-php-schema-in-shared-crate.md), accepted
with ticket 16. Ticket 16 left the translation in `crates/imedge-adapter-php-hub/` and created no
`imedge-php-schema`: this ticket creates that crate and moves the translation, its golden test, and
the edge's view of the change stream onto it, and the architecture test already names it
(`PHP_SCHEMA`).

The facts of the PHP hub's ingest hold as in SQLite mode: an entry the hub cannot write stops that
node's stream with the error stored in the node's row, and the hub looks every 12 seconds whether
an operator cleared it. A record type whose table or columns the schema lacks is such an entry. The
edge's PHP-hub adapter already withholds every record whose destination the schema lacks
(`schema/php-hub/central-schema.md`, *Scenario destinations*), so such an entry reaches the hub only
by a defect, which the stop makes visible.

Icinga Web 2 reads the inventory the Rust hub wrote and shows its nodes, as the stand-up of
`bench/icingaweb2.sh` shows them beside the PHP hub.

The hub acknowledges a position only once it is durable, in MySQL mode too
(API-hub-node-protocol §7). The server's settings decide that durability, not the hub. So the hub
reads them at start and refuses to start unless `innodb_flush_log_at_trx_commit` is 1, and
`sync_binlog` is 1 where the binary log is on. Its message names each setting, its value, and the
value it needs. The ticket offers no override: a position acknowledged from a commit the server
then loses would lose changes the edge node has trimmed. Both settings change at run time with
`SET GLOBAL`, so the operator need not restart the server.

The benchmark of `docs/plan/hub/05-hub-ingest-benchmark.md` measures the MySQL mode as well (Q-1,
Q-6).

## Acceptance criteria

- [ ] Given the same records of the golden files, when a PHP hub reads them from a PHP-hub adapter
      and the Rust hub in MySQL mode reads them over the hub link, each into a database of the
      central schema, then both databases hold the same rows in every table of the schema
      description's *Change stream entries*.
- [ ] Given the same change streams, when the hub writes them in SQLite mode and in MySQL mode, then
      both stores hold the same inventory records, read through the repository port.
- [ ] Given a create of a row that exists, when it is written, then the row keeps its old values and
      the stream flows on.
- [ ] Given an entry of a record type whose table the schema lacks, when it is written, then that
      node's stream stops at the position before it with the error stored, and another node's
      stream flows on; once the operator clears the error, the hub reads on within 12 seconds.
- [ ] Given a hub killed during ingest, when it restarts, then it continues each stream at its
      stored position, and no row is lost or written twice.
- [ ] Given entries of RRD files whose definitions come first in the stream, when they are written,
      then the foreign keys among the tables of RRD files hold.
- [ ] Given the Rust hub serving a database with the rows of a recorded walk, when a script drives
      Icinga Web 2 of `bench/icingaweb2.sh` over HTTP, then the views of the nodes, the targets, and
      the inventory show those rows without an error.
- [ ] Given a server with `innodb_flush_log_at_trx_commit` other than 1, or with the binary log on
      and `sync_binlog` other than 1, when the hub starts in MySQL mode, then it refuses to start,
      names each such setting with its value and the value it needs, and acknowledges no position.
- [ ] Given the harness of `docs/plan/hub/05-hub-ingest-benchmark.md` with the Rust hub in MySQL
      mode, when it measures back to back with the PHP hub in one quiet window, then the Rust hub
      reaches at least the PHP figure of changes per second in the central database, and 100 change
      sources at 1,000 changes per second stay within that ticket's bounds of 10 s and of 2 s within
      60 s. The result records the server's values of `innodb_flush_log_at_trx_commit`,
      `sync_binlog`, and the binary log it ran with. The maintainer runs and judges this criterion.

## Read first

- Touches: the MySQL adapter's crate, `crates/imedge-hub/`, `crates/imedge-app/`,
  `crates/imedge-contract-tests/hub-rows.py`, `bench/icingaweb2.sh`, `bench/baseline.py`,
  `schema/php-hub/central-schema.md`, `docs/ARCHITECTURE.md`
- DAT-hub-optionally-on-php-mysql (its *Enforcement*, the first two items),
  ARC-php-schema-in-shared-crate §2 and §7, API-hub-node-protocol §7.
- `schema/php-hub/central-schema.md`, *Change stream entries* and *Findings* 6.
- Glossary: **Change stream**, **Change stream entry**, **Translation**, **Central schema**.
- The golden path: the translation of the PHP-hub adapter, the ingest use case of
  `docs/plan/hub/04-change-streams-over-the-hub-link.md`, and the comparison of rows in
  `crates/imedge-contract-tests/hub-rows.py`.
- The seam: the MySQL adapter against MariaDB of the Dev Container; G-4 by `hub-rows.py`, extended
  to compare the rows of two hubs; Icinga Web 2 driven over HTTP.

## Blocked by

- docs/plan/hub/16-mysql-mode-opens-the-php-hub-database.md
- docs/plan/hub/05-hub-ingest-benchmark.md

## Mode

with the human for the criterion of Q-1 and Q-6: it needs the maintainer's quiet window on the
hardware of the baseline, and a figure below the PHP hub's is the maintainer's decision, not a
retry. The rest may run unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every other criterion, against MariaDB and Icinga Web 2 inside the Dev Container.
- The scope is the MySQL adapter's ingest; a wrong result costs one revert of the ticket's commits
  on the `feat/` branch, since no edge node changes.
- It touches the data migration path, which that ADR's clause 8 lets run unattended; the review
  checks it against the threats of the specification. It decides no ADR (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a difference in the comparison of two hubs' rows, which proves it right
  when empty.
- Stop when the comparison with the PHP hub stays unequal after three attempts for the same table,
  when Icinga Web 2 needs a resource outside the Dev Container, or when `scripts/check-all.sh` stays
  red three times for the same cause; then leave the state here and hand off with the benchmark
  criterion open for the maintainer.
