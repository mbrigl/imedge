# The import into SQLite has never read a MySQL database a Rust hub wrote

**Observed.** [DAT-mysql-mode-ends-with-rest §10](../adr/DAT-mysql-mode-ends-with-rest.md) ends
the MySQL mode with one import of each hub's database into SQLite, by the import of
[DAT-central-store-own-schema §9](../adr/DAT-central-store-own-schema.md). That import was built
and tested against databases the PHP hub wrote. At the end of the mode its source is a database a
Rust hub in MySQL mode wrote for months: the hub's own node record, the positions of the change
streams, and rows the PHP hub never wrote. No test imports such a database, and neither the
session of revision ticket 08 nor its reviewer checked that the import reads it.

**Where.** `imedge-hub import`; the tests of the import; the hub's tests in MySQL mode, which can
write the source database.

**Needed by.** The release that ends the MySQL mode. The maintainer decided on 2026-12-07 that
this is a backlog entry with its test, not part of revision ticket 08.
