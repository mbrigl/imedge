# OPS-baseline-benchmark-on-instruction: The baseline benchmark runs on instruction, and no table declares it

- **Status:** 🟢 accepted
- **Date:** 2026-12-27
- **Deciders:** Project maintainer
- **Applies to:** `scripts/bench-baseline.sh`, the exit codes of `bench/baseline.py run`, the comment of `nuc.toml` that names the project's scripts run on instruction, and the table `Benchmark self-test` of `nuc.toml`
- **Narrows:** NUC-checks-run-by-nuc §2

## Context

Q-1 asks that every decisive figure of the measured PHP baseline is met or exceeded. Q-6 gives the
scale an installation expects. `scripts/bench-baseline.sh` measures both: it runs
`bench/baseline.py run` inside the Dev Container. One run of the PHP node takes about 1.5 to 2
hours and up to about 880 GiB of the file system. One command makes two runs back to back and
compares them. That comparison decides criterion 2 of the baseline: two quiet runs of one boot
agree within 10 percent.

The script exits 1 when a figure was not measured, when the comparison does not decide criterion 2
as met, when the hub did not hold the scale of Q-6, or when the run aborted. So it fails on what
it measures, and it is a check, not a sensor. The maintainer and the sessions read that exit code
after a run on instruction.

[NUC-checks-run-by-nuc §2](NUC-checks-run-by-nuc.md) asks that each check of a project's own is a
`[[check]]` table of `nuc.toml`, except a command of the README's Build, Test & Run section, and
that `nuc gate` runs every declared check on every run. The exception spares a second table for the
build, test, and lint commands, which run as tables already. It does not take a check out of the
gate. The gate of this project takes about 9 minutes with a warm cache and about 45 minutes in CI.
A run of the benchmark costs that many times over and needs a quiet machine, so no hook and no CI
job can run it.

Up to template release v0.15.0 the benchmark ran on instruction as a sensor whose run costs a full
run of the checks or more, a kind of the template's earlier ADR on the checks. NUC-checks-run-by-nuc
carries that kind no longer. The take-up of v0.17.0 recorded the gap in the backlog. On 2026-12-27
the maintainer chose a narrowing ADR over a sensor.

A project ADR may narrow a `NUC-` clause and must name it in its `Narrows:` field
([NUC-base-is-fixed §1](NUC-base-is-fixed.md)).

## Decision

We will run the baseline benchmark on a human's instruction only, as a check that no `[[check]]`
table declares.

1. **The benchmark.** `scripts/bench-baseline.sh` may run only on a human's instruction.
   - No `[[check]]` table of `nuc.toml` may declare it.
   - The comment of `nuc.toml` that names the project's scripts run on instruction must name it.
   - The table `Benchmark self-test` of `nuc.toml` must run its self-test in `nuc gate`, without a
     node and without a measurement run.
2. **The exit codes.** The script must exit 1 in each of these cases:
   - a figure was not measured;
   - the comparison does not decide criterion 2 as met;
   - the hub did not hold the scale of Q-6;
   - the run aborted, or a check of the script refused it.

   It must exit 0 only when none of them occurs.
3. **The header.** The header of the script must cite this ADR for its run on instruction.
4. **No other check.** This ADR names one script. Another check of this project that no table
   declares needs an ADR of its own.

**Out of scope:**

- what the benchmark measures, and how it decides criterion 2, which `bench/` holds;
- a check that needs a crate no build fetches, which OPS-uncached-crate-check-runs-offline decides;
- the project's sensors that cost a full run, which no clause of NUC-checks-run-by-nuc asks to
  declare;
- the hardware and the quiet window of a run.

## Latitude

None.

## Alternatives considered

- **A sensor.** The script reports what it measures and exits 0 on a missed criterion, and 1 only
  on an aborted run. It needs no ADR. It drops the failure that tells the maintainer at once that
  Q-1 or criterion 2 is not met, and a session that reads only the exit code would miss it.
- **A kind of its own.** The ADR lets any check whose run costs far more than the gate run on
  instruction. It covers a later benchmark too. It lets a session move a slow check out of the gate
  by its own judgement of the cost, without a decision.
- **The exception of the README.** The benchmark stands as a bullet of the README's Build, Test &
  Run section, so it would need no table. That reading gives any check a way out of the gate by a
  bullet. The decision that held the outside consumer check on instruction up to 2026-12-30 read
  clause 2 otherwise for a bullet of the same section.
- **A table with a guard.** A `[[check]]` table runs the script, which exits 0 at once unless a
  variable asks for a run. The gate then runs a check that decides nothing, and the table claims a
  check the gate does not make.
- **No decision.** The script stays an undeclared check against clause 2, and each review sends it
  back.

## Sources / Prior art

- [NUC-checks-run-by-nuc](NUC-checks-run-by-nuc.md) and
  [NUC-base-is-fixed §1](NUC-base-is-fixed.md).
- [OPS-uncached-crate-check-runs-offline](OPS-uncached-crate-check-runs-offline.md), which
  narrows the same clause for a check that needs a crate no build fetches.
- The header of `scripts/bench-baseline.sh` and the run commands of `bench/baseline.py`, which
  give the cost of a run and the exit codes.
- The gate runs of 2026-12-26: about 9 minutes locally with a warm cache, about 45 minutes in CI.

## Consequences

- Positive: the hooks and CI stay within their budget, and the benchmark keeps the failure that
  decides Q-1 and criterion 2 at once.
- Positive: clause 4 keeps the exception to one named script.
- Negative: the benchmark runs only when a human asks for it. A change that slows the node down can
  reach `main` green.
- Negative: one more ADR narrows NUC-checks-run-by-nuc §2 beside
  OPS-uncached-crate-check-runs-offline.
- Follow-ups: whether a smaller run of the benchmark can decide a part of Q-1 within the gate.

## Enforcement

The table `Benchmark self-test` of `nuc.toml` runs `scripts/test-bench-baseline.sh` in `nuc gate`,
without a node (clauses 1 and 2). That self-test must cite this ADR.

**Not mechanically decidable:** no script reads which instruction started a run. The review holds
these judgements:

- whether no `[[check]]` table declares the benchmark, and whether the comment of `nuc.toml` names
  it as run on instruction (clause 1);
- whether the exit codes still follow clause 2 after a change to `bench/baseline.py`;
- whether the header cites this ADR (clause 3);
- whether another undeclared check leans on this ADR (clause 4).
