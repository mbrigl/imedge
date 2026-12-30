# Ticket: The trap test of a failing build waits for events, not for the clock

## What to build

`a_build_that_keeps_failing_raises_the_engines_boots_once` in
`crates/imedge-adapter-snmp/tests/traps.rs` failed in `nuc gate` on the branch of pull request #77,
at 240f2f95, while the host's load average stood near 170 on 24 cores. It passed when run again.
Its hand-off says that the test then passed 10 times, alone and in parallel, and failed once more
in parallel under the same load. Its trap code was the same as at afff93af and 13583566, whose
gates passed.

The test breaks the convention *A test orders by events, not by the clock* twice:

- it sleeps 5 seconds for "at least two more attempts" of the failing build before it reads the
  boots;
- it sends the SNMPv3 inform as soon as it hands over the right credential. The single
  `snmpinform` then waits 5 seconds per try, with 2 retries, for the receiver to look, restart the
  engine, derive the keys, build the processor, and answer the discovery and the inform. Under
  load the window can close before the build.

The test waits instead for the events it rests on:

- the failed builds, by their count of lines in the log;
- the processor built with the right credential, by an event the test can read, before the inform
  is sent.

The test keeps one bound, as a guard against a hang. The convention says that a stress run proves
the fix only where it fails on the unfixed tree. So the hand-off names the stall the session
injected at the build, or the load, under which the unfixed test fails and the fixed one passes.

## Acceptance criteria

- [ ] Given the fixed test, when it runs alone and in the adapter's suite, then it passes, and it
      sleeps for no fixed time before an assertion.
- [ ] Given a stall injected before the build of the receiver, of at least the inform's whole
      window, when the unfixed test runs, then it fails; when the fixed test runs, then it passes.
- [ ] Given a build that keeps failing, when the fixed test reads the engine's boots after at least
      two failed attempts, then the boots are 2, as today.

## Read first

- Touches: `crates/imedge-adapter-snmp/tests/traps.rs` (the test and the `Rig` it uses).
- `docs/CONVENTIONS.md`: *A test orders by events, not by the clock*.
- `crates/proto-snmp/src/traps.rs`: `Receiving::look`, `restart_engine`, `build`, and
  `PAUSE_AFTER_FAILURE`.
- The hand-off commit of pull request #77, *Doubts*, *Could not confirm*, for the failure under
  load.

## Blocked by

- None (can start immediately)

## Mode

unattended

Review: own. The test hands over SNMPv3 credentials (OPS-claude-code-splits-reviews §8).

- **A test decides it:** the test itself, and its failure on the unfixed tree under the injected
  stall.
- **Isolated:** one test and its rig. A wrong result costs one revert.
- **The harness:** it touches nothing the maintainer keeps, and it is one ticket of the cap.
- **Noticed and undone:** a test that still fails under the stall, or passes on the unfixed tree,
  shows a wrong fix; the revert undoes it.
- **The stop:** the session hands off when no event of the receiver tells a built processor
  without a change to `proto-snmp`. Such a hook is a change to the protocol crate and its feature
  `testing`, which the maintainer decides.
