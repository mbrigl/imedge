# Ticket: A workspace outside this repository builds the protocol crates

## What to build

A script builds a small workspace outside this repository that depends on `proto-tcp`,
`proto-icmp`, and `proto-snmp` by a git dependency on the local clone at the current commit, with
the patch entry of `proto-snmp`'s README, and runs the crates' tests there. It shows G-13 and that
the patch reaches a consumer only through that consumer's own entry.

## Acceptance criteria

- [ ] Given the current commit, when the script runs offline in the Dev Container, then the outside
  workspace builds and the padding test of `proto-snmp` passes there.
- [ ] Given the same workspace without the patch entry, when the script runs its variant, then the
  padding test fails, and the script reports that as expected.
- [ ] Given the script, when it ends, then it leaves no file in the tree outside `.scratch/` or a
  temporary directory.
- [ ] Given the branch, when `scripts/check-all.sh` runs, then it is green.

## Read first

- Touches: `scripts/`, `crates/proto-snmp/README.md`, `docs/ARCHITECTURE.md`
- OPS-consumers-name-async-snmp-patch and OPS-protocol-crates-start-here; G-13.
- Conventions of scripts: `NUC-checks-are-bash` and the existing self-tests under `scripts/`.

## Blocked by

- docs/plan/protocol-crates/05-snmp-trap-receiver.md

## Mode

unattended; Review: own.

- The script's run decides each criterion; the scope is one script; a revert undoes it.
- It is the one open ticket.
- A wrong result shows as a failing run; a green run with the patch and a red one without it prove
  it right.
- Stop: Cargo cannot resolve the git dependency offline from the local clone, which needs a
  decision on how G-13 is shown; or a third failed attempt.
