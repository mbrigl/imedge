# Ticket: The install check reads its cases from a table, and its exception from the check tables ends

## What to build

The rule `docs/check-tables` of `scripts/check-docs.sh` holds every check `scripts/check-<name>.sh`
but `scripts/check-all.sh` to a table `scripts/fixtures/check-<name>*.txt` that its self-test
reads. One check passes without one: `scripts/check-install.sh`, named on a line `# No table:` of
the rule's table `scripts/fixtures/check-docs-record.txt`, as decided by the maintainer on
2026-12-08. Its self-test `scripts/test-check-install.sh` holds over 600 lines of scenarios that
run the installation against stand-in programs: a package manager, `useradd`, `sysctl`,
`systemctl`, and more, each case with steps and assertions of its own. The notation of the other
tables, one line a case and one key and its data a finding, does not state them as they are.

Three parts:

- The messages of `scripts/check-install.sh` end in a key, `[install/<rule>:<reason>]`, as the
  other checks' do. Today they carry none, so no case can expect a key.
- The cases of `scripts/test-check-install.sh` move into `scripts/fixtures/check-install.txt`, in
  the form of the other tables and with a header that says all a port reads from it: the
  stand-ins, their defaults, and the steps that change them. The self-test reads them through
  `table_holds` of `scripts/lib/selftest.sh`. Each case expects a key and the data of its finding,
  never its wording. None is dropped, and the count of cases does not fall. A case the notation
  cannot state stays in the self-test, and its header says why, as `scripts/test-check-docs.sh`
  does for its four.
- The line `# No table: scripts/check-install.sh` leaves `scripts/fixtures/check-docs-record.txt`,
  so that the rule holds every check without an exception. Once the self-test reads the table,
  the rule fails the line as stale, `[docs/check-tables:stale]`.

## Acceptance criteria

- [ ] Given the tree, when `scripts/check-install.sh` fails on a fixture, then each line of its
      findings ends in a key `[install/<rule>:<reason>]`.
- [ ] Given the tree, when `scripts/test-check-install.sh` runs, then it reads its cases from
      `scripts/fixtures/check-install.txt` and passes at least the cases it passes today, each
      inline case left named in its header with the reason.
- [ ] Given `scripts/fixtures/check-docs-record.txt`, when it is read, then no line `# No table:`
      names `scripts/check-install.sh`, and `scripts/check-docs.sh` passes.
- [ ] Given this repository, when `scripts/check-all.sh` runs, then it passes.

## Read first

- Touches: `scripts/check-install.sh`, `scripts/test-check-install.sh`,
  `scripts/fixtures/check-install.txt`, `scripts/fixtures/check-docs-record.txt`,
  `scripts/lib/selftest.sh`
- `docs/CONVENTIONS.md`: "A check's cases are a table" and "A self-test asserts what it builds".
- `scripts/fixtures/check-hooks.txt` and `scripts/test-check-hooks.sh`, a table whose steps change a
  copied tree, and `scripts/fixtures/check-devcontainer.txt` with its self-test, the pattern of the
  rewording pass.
- The rule `docs/check-tables` in the header of `scripts/check-docs.sh`.

## Blocked by

- docs/plan/revision-2026-11-18/01-the-hooks-pin-check-reads-its-cases-from-a-table.md

## Mode

with the human: the notation of the table for scenarios with stand-ins is a design the human
reviews before the cases move, and the move touches the self-test of the installation that the
README promises. A test decides each criterion, and a wrong result costs one revert. Stop and hand
off when a case cannot be stated in the notation without a step that only this case uses, and name
the cases that would stay inline.
