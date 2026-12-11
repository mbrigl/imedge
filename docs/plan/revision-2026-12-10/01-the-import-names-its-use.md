# Ticket: The hub's import names its use, so a missing option cannot pick the wrong one

## What to build

`imedge-hub import` serves three uses through one function, `import` of
`crates/imedge-hub/src/import.rs`, told apart by two options that exclude each other:

- the import of shadow operation, from the PHP hub's database, with `--php-store <uuid>`, which
  leaves out the RRD files of the PHP hub's own metric store (ticket 03 of takeover-hardening);
- the import that ends the MySQL mode, from a Rust hub's database, with `--ends-mysql-mode`, which
  writes the mark of the switch (ticket 05 of takeover-hardening,
  [SEC-tokens-name-node-until-switch §10](../../adr/SEC-tokens-name-node-until-switch.md));
- the switch's own import, which passes neither.

The function grew one option per ticket, and each option brought a refusal of the other. The
whole-branch review of takeover-hardening found the gaps this shape leaves:

- Round 1, a lesser finding: `--php-store` is optional, so an operator who leaves it out in shadow
  operation gets the old placement of the PHP hub's own files under an edge node. Only the README
  tells the operator.
- Round 2, a recommendation left to the maintainer: `--ends-mysql-mode` accepted a source in MySQL
  mode that lacks the mark of the switch. The maintainer approved that guard on 2026-12-10, and
  the branch `fix/ends-mysql-mode-needs-the-mark` lands it: the import refuses such a source,
  names the mark, and writes nothing. That branch is no ticket of this plan; where its guard is
  not on `main` when this ticket starts, the session waits for its merge rather than writing the
  guard again. What stays open is the first gap.

This ticket makes the import name its use, so that no use follows from an option left out. It is
with the human, since the form changes the operator's command line and the runbooks. Options to
put to the maintainer:

1. The import refuses a source that is neither an end of the MySQL mode nor named with
   `--php-store`, unless the operator says the source's PHP hub has no store of its own.
2. Two subcommands, such as `import shadow --php-store <uuid>` and `import end-mysql-mode`, with
   the switch calling the shared part directly.
3. Nothing more: the guard of round 2 stands, and the README alone tells the operator to name
   `--php-store` in shadow operation.

## The maintainer's choice

Option 1, chosen on 2026-12-11: the import refuses a source that is neither an end of the MySQL
mode nor named with `--php-store`, unless the operator says the source's PHP hub has no store of
its own.

The form of that saying, decided by the maintainer on 2026-12-11: the flag `--no-php-store` of
`imedge-hub import`. It excludes `--php-store <uuid>` and `--ends-mysql-mode`, and the import
refuses a pair of them, naming both. An import that is neither the end of the MySQL mode nor the
switch's own import names `--php-store <uuid>` or `--no-php-store`; without either it refuses,
names what is missing, and writes nothing. The switch's own import passes neither and keeps its
result, the PHP hub's files kept as the hub's own.

## Acceptance criteria

- [ ] Given the maintainer's choice among the options, when the ticket starts, then the choice
      stands in this file before any code changes.
- [ ] Given an import of shadow operation without the option the chosen form requires, when it
      runs, then it refuses, names what is missing, and writes nothing.
- [ ] Given the switch in SQLite mode, when it imports, then its result is as before, the PHP
      hub's files kept as the hub's own.
- [ ] Given the tests `the_import_of_shadow_operation_leaves_the_php_hubs_own_files_out` and
      `the_import_command_takes_a_database_a_rust_hub_in_mysql_mode_wrote`, when they run against
      MariaDB, then they pass in the chosen form.
- [ ] Given the README's import section and `docs/manual/03-constellation-b.md` and
      `docs/manual/06-parallel-operation.md`, when the ticket lands, then they name the chosen form.

## Read first

- Touches: `crates/imedge-hub/src/import.rs`, `crates/imedge-hub/src/main.rs`,
  `crates/imedge-hub/src/switch.rs`, `crates/imedge-hub/tests/import.rs`,
  `crates/imedge-hub/tests/compare.rs`, `README.md`, `docs/manual/03-constellation-b.md`,
  `docs/manual/06-parallel-operation.md`, `docs/manual/07-reference.md`.
- [SEC-tokens-name-node-until-switch](../../adr/SEC-tokens-name-node-until-switch.md), clause 10
  and its *Latitude* on how the import tells the end of the MySQL mode.
- [DAT-mysql-mode-ends-with-rest §10](../../adr/DAT-mysql-mode-ends-with-rest.md),
  [DAT-central-store-own-schema](../../adr/DAT-central-store-own-schema.md), clauses 9 to 12.
- `docs/CONVENTIONS.md`: *A command of several steps says what each failure leaves*.

## Blocked by

- None (can start immediately)

## Mode

with the human: the maintainer chooses the form of the operator's command, which changes the
runbooks of shadow operation and of the end of the MySQL mode. After the choice, the rest may run
unattended under the conditions of
[`AGENTS.md` §4](../../../AGENTS.md#4-working-style); the stop is a form that needs a new clause of
an ADR, at which the session hands off.
