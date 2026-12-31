# OPS-uncached-crate-check-runs-offline: A check that needs a crate no build of the workspace fetches runs on instruction, offline, and no table declares it

- **Status:** 🟡 proposed
- **Date:** 2026-12-31
- **Deciders:** Project maintainer
- **Applies to:** the comment of `nuc.toml` that names the project's scripts run on instruction, and every check of this project that needs a crate no build of the workspace fetches
- **Supersedes:** [OPS-uncached-crate-check-on-instruction](OPS-uncached-crate-check-on-instruction.md)
- **Narrows:** NUC-checks-run-by-nuc §2, NUC-checks-run-by-nuc §3

## Context

[NUC-checks-run-by-nuc §2](NUC-checks-run-by-nuc.md) requires that each check of a project's own
is a `[[check]]` table of `nuc.toml`, and that `nuc gate` runs every declared check on every run.
[NUC-checks-run-by-nuc §3](NUC-checks-run-by-nuc.md) has the hooks and CI run the checks by
`nuc gate`. [NUC-checks-run-by-nuc §5](NUC-checks-run-by-nuc.md) names two kinds of the
template's scripts that run on instruction. It binds no script of a project.

A check may need a crate that neither the workspace's build nor a clean CI job downloads. Run
offline, by `--offline`, it cannot fetch the crate either, so in CI and on a fresh clone it cannot
run. In the gate with the network, a run without a network fails, and so does every hook that runs
the gate then. A project ADR may narrow a `NUC-` clause and must name it in its `Narrows:` field
([NUC-base-is-fixed §1](NUC-base-is-fixed.md)).

OPS-uncached-crate-check-on-instruction decided this exception for one such check,
`scripts/check-outside-consumer.sh`. Its leg without the patch entry needed the release
async-snmp 0.18.1, which the workspace patched away. Since
[OPS-async-snmp-from-its-release](OPS-async-snmp-from-its-release.md), the workspace builds on the
release with no patch. The outside consumer check needs no crate the build lacks, so its exception
ended under clause 4 of OPS-uncached-crate-check-on-instruction, and a `[[check]]` table declares
it. The exception covers no check of this project today. The old ADR still names the outside
consumer check as such a check in its clause 3, and the end of the patch in its *Out of scope*.

The maintainer decided on 2026-12-31, for ticket 02 of the design revision of 2026-12-30:

- one superseding ADR per ADR that still decides on the copy, through `propose-adr`;
- the exception stays, for a later check that needs a crate no build of the workspace fetches;
- this successor names neither `scripts/check-outside-consumer.sh` as such a check nor the end of
  the patch;
- no other decision changes.

## Decision

We will run a check that needs a crate no build of the workspace fetches on instruction, offline,
and declare it in no `[[check]]` table.

1. **The exception.** A check of this project may need a crate that neither the workspace's
   build nor a clean CI job fetches. Such a check may run only on a human's instruction.
   - The check must run offline.
   - No `[[check]]` table of `nuc.toml` may declare it, and the comment of `nuc.toml` that names
     the project's scripts run on instruction must name it.
   - A `[[check]]` table of `nuc.toml` must run its self-test in `nuc gate`, without the crate it
     needs.
2. **The header.** The header of such a check must name the crate it needs and cite this ADR.
3. **The end.** Such a check ends its exception when the workspace's build or a clean CI job
   fetches the crate it needs. The maintainer must then declare it in a `[[check]]` table of
   `nuc.toml`.

**Out of scope:**

- the scripts of the template that run on instruction, which
  [NUC-checks-run-by-nuc §5](NUC-checks-run-by-nuc.md) decides;
- the project's sensors that cost a full run, which stay undeclared under
  [NUC-checks-run-by-nuc](NUC-checks-run-by-nuc.md) without an ADR;
- how a human fills Cargo's cache before a run.

## Latitude

None.

## Alternatives considered

- **Let the exception go.** No check of this project needs it today, so no successor would leave
  the record shorter. A later check of that kind would then break
  [NUC-checks-run-by-nuc §2](NUC-checks-run-by-nuc.md), or wait for a new ADR. The maintainer kept
  the exception.
- **In the gate, with the network.** A `[[check]]` table runs the check in `nuc gate`, and the
  check fetches its crate. A run without a network fails, and so does every hook that runs the
  gate then.
- **A sensor.** The script reports and never fails. It loses the failure that makes it a check.
- **A normalization by the skill `normalize`.** It restates the whole specification and every ADR
  in force, and may delete an ADR whose exception covers nothing. It may start only once
  `docs/plan/` holds no ticket. The maintainer chose one successor per ADR.

## Sources / Prior art

- [NUC-checks-run-by-nuc](NUC-checks-run-by-nuc.md) and
  [NUC-base-is-fixed §1](NUC-base-is-fixed.md).
- Cargo's `--offline` flag, which refuses to fetch from the network
  (<https://doc.rust-lang.org/cargo/commands/cargo-build.html>, recalled, not fetched).
- OPS-uncached-crate-check-on-instruction, and the *Consequences* of
  OPS-async-snmp-from-its-release on its clause 4.
- `nuc.toml`, the tables `Outside consumer self-test` and `Outside consumer`.

## Consequences

- Positive: the hooks and CI stay offline, and a run without a network stays green.
- Positive: no clause of this decision names the outside consumer check or the patch of
  async-snmp.
- Negative: a check under the exception runs only when a human remembers it. A change that breaks
  what it holds can reach `main` green.
- Negative: a human fills Cargo's cache with the crate it needs before the first run.
- Negative: the exception covers no check today, and stays in the record until one needs it.
- Follow-ups: none.

## Enforcement

**Not mechanically decidable:** no script reads which crate a check needs or whether a build
fetches it. No check of this project needs such a crate today, so no table runs the self-test of
one. The review holds these judgements:

- whether no `[[check]]` table declares such a check, and whether the comment of `nuc.toml`
  names it as run on instruction (clause 1);
- whether a check named on instruction needs a crate that no build of the workspace fetches
  (clause 1);
- whether such a check has a self-test that a `[[check]]` table runs (clause 1);
- whether its header names that crate and cites this ADR (clause 2);
- whether the workspace's build or a clean CI job fetches the crate by now (clause 3).
