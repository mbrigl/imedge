# Ticket: The boundary test of the PHP hub takes a table name from SQL, not from any two words

## What to build

`no_crate_but_the_php_hub_adapter_names_the_php_hub` of `crates/imedge-node/tests/architecture.rs`
holds [ARC-php-schema-in-shared-crate §6](../../adr/ARC-php-schema-in-shared-crate.md): no crate
but the PHP hub's crates names a table of the PHP hub's schema. A table whose name is one plain
word, such as `tenant`, counts where it stands quoted on its own or after an SQL keyword
(`php_hub_tables_in`, `SQL_BEFORE_TABLE`). The words are split from the whole source file, so
Rust code matches too.

Four of the fourteen red runs of `scripts/check-all.sh` that the hub plan logged were this
test's false findings, each costing a run of 5 to 30 minutes and a rework of words. Each named the
plain word `tenant`, in files where no SQL names it:

- ticket 20, twice: `imedge-adapter-sqlite/src/metric_files.rs` and `imedge-app/src/import.rs`;
- ticket 21: `mac.into()),` followed by `tenant:` in a unit test of `compare.rs`, read as
  `INTO tenant`;
- ticket 24: `imedge-adapter-sqlite/src/administration.rs`, `lib.rs`, and
  `imedge-app/src/ports.rs`.

The hub's own SQLite schema names its table `tenants`, so none of them was SQL of the PHP hub.
A further red run of `scripts/check-build.sh` alone at ticket 21, not counted above, named `tenant`
in `compare.rs` falsely and `snmp_system_info` truly: a draft of `compare.rs` that was never
committed named that table of the PHP hub.

The test keeps what it finds today in SQL, but takes a plain-word table only from text that is
SQL: a string literal, or the text of a file of SQL, whose words after a keyword that names a
table name it. Rust identifiers, field names, and method calls outside a string name none. A
quoted plain word counts only inside such SQL text. The session decides how the test tells a
string literal from code, and how far it reads raw strings, and says why in the hand-off.

## Acceptance criteria

- [ ] Given the texts of the false findings above as cases, when the test's finder runs on them,
      then it finds no table.
- [ ] Given `"SELECT name FROM tenant"` in a string of a crate outside the PHP hub's crates, when
      the finder runs, then it finds `tenant`.
- [ ] Given `snmp_system_info`, a table of the PHP hub whose name is not one plain word, in the
      source of a crate outside the PHP hub's crates, when the finder runs, then it finds it.
- [ ] Given every case `a_php_hub_table_or_method_outside_the_adapter_is_found` and its siblings
      hold today, when the tests run, then each passes unchanged.
- [ ] Given this repository, when `scripts/check-all.sh` runs, then the test passes.

## Read first

- Touches: `crates/imedge-node/tests/architecture.rs`
- [ARC-php-schema-in-shared-crate](../../adr/ARC-php-schema-in-shared-crate.md): its header,
  *Decision*, and *Enforcement*.
- `docs/CONVENTIONS.md`: "A test of a defence builds the attack".

## Blocked by

- None (can start immediately)

## Mode

unattended: the tests decide each criterion; the change stays in one test file, and a wrong result
costs one revert. It touches no path that OPS-claude-code-human-merges keeps with the human, and it
fits under the cap on open agent work of
[OPS-claude-code-human-merges §6](../../adr/OPS-claude-code-human-merges.md), one ticket while the
plan runs in sequence. The session must not weaken a case the test holds today. Where a case cannot
pass with the narrower reading, the session stops and hands that case off.
