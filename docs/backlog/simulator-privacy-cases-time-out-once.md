# The DES and 3DES cases of the simulator test timed out once

**Observed.** On 2026-11-29 one run of `scripts/check-all.sh` on `feat/mesh-hardening`, at
a849553, failed `every_version_authentication_and_privacy_answers`
(`crates/imedge-adapter-snmp/tests/simulator.rs`). The twelve cases of DES and 3DES privacy, with
every authentication protocol, timed out. The AES cases in the same run answered. The test passed
alone right after, in 1.4 s, and in a run of `scripts/check-all.sh` earlier that day, with
snmpsim's pysnmp 7.1.34 and cryptography 50.0.2 unchanged since 02:17 that day. Right after the
failing run, two processes of another session, of snmpsim or `cargo test`, still ran on the same
machine. The simulator's log
was gone by the time the failure was looked at, so nothing shows why the cases failed.

The failure was selective by protocol, which argues against plain load (the review of ticket 16
of revision-2026-11-28, finding 4):

- Exactly the twelve DES and 3DES cases failed, and every AES case of the same run answered.
- DES and 3DES come first in each authentication group (`PRIVACY` in `tests/common/mod.rs`).
- The test sends all 51 targets at once, with a timeout of 2 s and 1 retry
  (`common::collector`).
- Load would time out the cases late in that order, across the privacy protocols, not the first
  two of each group.

So the cause points at the path of DES and 3DES: the decrepit TripleDES of cryptography 50 in
pysnmp, the key localization, or the handling of engine time and boots for those users. The later
full runs of `scripts/check-all.sh` that day passed, at 67e7a1a and twice at 434791f.

A flaky test is a defect
([`AGENTS.md` §5](../../AGENTS.md#5-quality-bar--definition-of-done)), so nobody re-ran the checks
until they were green.

**Where.** `crates/imedge-adapter-snmp/tests/simulator.rs` and `tests/common/mod.rs` (the
simulator's start, its timeouts, and its temporary directory, removed after the run).

**Options for the maintainer.**

- Keep the simulator's log of a failing run, and find out why DES and 3DES alone time out: their
  path in pysnmp and cryptography, an engine ID or time shared between agents, a timeout too short
  for the slower ciphers, or, least likely by the evidence above, load from a second snmpsim.
- Give the privacy cases a timeout that names the load it holds under.
