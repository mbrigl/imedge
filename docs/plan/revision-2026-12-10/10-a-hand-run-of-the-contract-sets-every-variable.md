# Ticket: A hand run of the contract suite sets every variable its cases need

## What to build

Ticket 06 of takeover-hardening (491688fd) added the case "a table past the bound of an answer" of
`crates/imedge-contract-tests/cases/snmp.scenario.json`. It needs the fixture variable
`largeDeviceAddress`: a target whose table takes the answer of `snmp.scenario` past 16 MiB. The
compat adapter's test and `crates/imedge-contract-tests/tests/suite.rs` give it a value. The hand
runs of `crates/imedge-contract-tests/rust-node.py`, `php-node.py`, and `rust-hub.py` do not, so
each fails that one case on the missing variable. Q-5's run against a real Rust node is one of
those scripts. The whole-branch review named it as a lesser finding, and the hand-off left it to
the maintainer, since the bench simulators hold no such device.

The maintainer chooses one of:

1. The bench gives a simulated device whose table passes the bound, and the scripts set
   `largeDeviceAddress` to it.
2. The runner of the suite skips a case whose variable a run does not set, and names each skipped
   case on a line of its own, so that a run reports what it did not decide.
3. The case moves out of the shared suite into the compat adapter's tests, and the contract keeps
   the deviation as a note.

## The maintainer's choice

Option 2, chosen on 2026-12-11: the runner of the suite skips a case whose variable a run does not
set, and names each skipped case on a line of its own.

## Acceptance criteria

- [ ] Given the maintainer's choice, when the ticket starts, then the choice stands in this file.
- [ ] Given a hand run of `rust-node.py` against a Rust node, when it runs the suite, then no case
      fails on a missing variable.
- [ ] Given option 2, when a run leaves `largeDeviceAddress` unset, then it names the case it
      skipped, and a run that sets every variable skips none.
- [ ] Given `crates/imedge-contract-tests/tests/suite.rs` and the compat adapter's tests, when they
      run, then the case of the bound still runs and passes.

## Read first

- Touches: `crates/imedge-contract-tests/` (its runner, `rust-node.py`, `php-node.py`,
  `rust-hub.py`, the case file), and `bench/` where option 1 adds a device.
- [API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md); Q-5 of
  `docs/SPECIFICATION.md`; ticket 07 of this revision.
- The paragraph on `imedge-contract-tests` of `docs/ARCHITECTURE.md`.
- `docs/CONVENTIONS.md`: *A figure is measured*, *Absence is no answer*.

## Blocked by

- docs/plan/revision-2026-12-10/07-q-5-names-the-deviations-of-the-edge-node.md

## Mode

with the human: the maintainer chooses between a new simulated device, a skip in the contract's
runner, and moving the case; each changes what Q-5's run decides. After the choice, the rest may
run unattended under the conditions of
[`AGENTS.md` §4](../../../AGENTS.md#4-working-style), with the stop at a device that needs more
than 1 GB of memory to serve.
