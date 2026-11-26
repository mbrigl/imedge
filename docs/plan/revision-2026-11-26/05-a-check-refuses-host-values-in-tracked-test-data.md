# Ticket: A check refuses values of the host in tracked test data

## What to build

The review of ticket 33 found host values in the committed captures of the Dev Container's snmpd:
a locally administered MAC with three real octets, `/home`, `/workspaces`, `.claude`, and
vscode-server paths, the kernel and CPU strings, and the NET-SNMP log table. The rework rewrote
the whole commit series, the dispatcher's own grep then found real values in the unit-test
fixtures as well, and the leaking commits survive as unreachable local objects because the reflog
purge was denied. A grep decides most of it, so it becomes a check
([`AGENTS.md` §5](../../../AGENTS.md#5-quality-bar--definition-of-done)).

A new check `scripts/check-host-values.sh` reads its patterns from a table under
`scripts/fixtures/` and fails on a tracked file under the test data (`crates/*/tests/`,
`tools/walks/`, `bench/` fixtures, the contract recordings) that holds one: the paths of the
Dev Container's home and workspace, the paths of the agent's own configuration, and the host name,
kernel release, and MAC addresses the check reads from the machine it runs on. A pattern that is
anonymised data on purpose stands in an allow-list of the table with its reason. `check-all.sh`
runs it.

## Acceptance criteria

- [ ] Given a fixture file under `crates/x/tests/` that holds `/home/vscode`, when the check runs,
      then it fails and ends its line in its key.
- [ ] Given a fixture that holds the running host's kernel release, when the check runs, then it
      fails.
- [ ] Given an allow-listed value, when the check runs, then it passes.
- [ ] Given this repository, when `scripts/check-all.sh` runs, then the check passes.

## Read first

- Touches: `scripts/check-host-values.sh`, `scripts/test-check-host-values.sh`,
  `scripts/fixtures/check-host-values.txt`, `scripts/check-all.sh`, `CONTRIBUTING.md` (the list
  of checks)
- NUC-checks-are-bash, *Decision*; `docs/CONVENTIONS.md`: "A check's cases are a table", "A
  self-test asserts what it builds".
- `tools/walks/checklist.toml`: what the anonymisation already drops.

## Blocked by

- None (can start immediately)

## Mode

unattended: the self-test's table decides each criterion; a new check, undone by one revert. A
false finding on the existing tree is a wrong result, seen at once in `check-all.sh`. Stop and
hand off when a value of the existing tree is neither anonymised data nor a leak to the session's
judgement.
