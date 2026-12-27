# The benchmark fails like a check, and no table declares it

**Observed.** `scripts/bench-baseline.sh` exits 1 where criterion 2 or the scale of Q-6 is not
met, so it decides like a check. Up to template release v0.15.0 it ran on a human's instruction
as the third kind of the template's earlier ADR on the checks, a sensor whose run costs a full
run of the checks or more. Template release v0.16.0 replaced that ADR by NUC-checks-run-by-nuc,
which carries that kind no longer. Its clause 2 asks that each check of a project's own is a
`[[check]]` table of `nuc.toml`, and no ADR of this project narrows it for the benchmark. The
review of the take-up of v0.17.0 found it on 2026-12-26.

**Where.** `scripts/bench-baseline.sh` (its header, line 30, and its exit codes),
`scripts/test-bench-baseline.sh`, and the comment of `nuc.toml` above the project's tables that
names the scripts run on instruction.

**What decides it.** The maintainer chooses one:

- the benchmark becomes a sensor, which reports and exits 0 on a missed criterion, with its
  self-test changed to match;
- a project ADR narrows NUC-checks-run-by-nuc §2 for it, as
  OPS-uncached-crate-check-on-instruction does for the outside consumer check.
