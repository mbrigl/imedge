# OPS-uncached-crate-check-on-instruction: A check that needs a crate no build of the workspace fetches runs on instruction, offline, and no table declares it

- **Status:** ⚪ superseded by OPS-uncached-crate-check-runs-offline
- **Date:** 2026-12-26
- **Deciders:** Project maintainer
- **Applies to:** `scripts/check-outside-consumer.sh`, the comment of `nuc.toml` that names the project's scripts run on instruction, the table `Outside consumer self-test` of `nuc.toml`, and every check of this project that needs a crate no build of the workspace fetches
- **Supersedes:** [OPS-outside-consumer-check-on-instruction](OPS-outside-consumer-check-on-instruction.md)
- **Narrows:** NUC-checks-run-by-nuc §2, NUC-checks-run-by-nuc §3

## Context

G-13 asks that a workspace outside this repository builds the protocol crates at a pinned
revision. [OPS-async-snmp-vendored-and-patched](OPS-async-snmp-vendored-and-patched.md) asks that
such a workspace patches async-snmp with this repository's copy. `scripts/check-outside-consumer.sh`
shows both. It builds the protocol crates in an outside workspace with the patch entry and runs the
test of the padding there. It then holds that the same workspace fails without the patch entry. It
fails on what breaks those rules, so it is a check, not a sensor.

Its leg without the patch entry needs the release async-snmp 0.18.1 in Cargo's cache. Neither this
workspace's build nor a clean CI job downloads that release, since the workspace patches it away.
The script runs offline, by `--offline`, so nothing fetches it either. In CI and on a fresh clone
the leg cannot run.

The earlier ADR on this check, OPS-outside-consumer-check-on-instruction, placed it as a fourth
kind beside the three kinds of script that the template's earlier ADR on the checks ran on
instruction. Template release v0.16.0 superseded that ADR on the checks by
[NUC-checks-run-by-nuc](NUC-checks-run-by-nuc.md), and v0.17.0 removed its file. The new ADR does
not carry the three kinds:

- [NUC-checks-run-by-nuc §5](NUC-checks-run-by-nuc.md) names two kinds of the template's scripts
  that run on instruction. It binds no script of a project.
- [NUC-checks-run-by-nuc §2](NUC-checks-run-by-nuc.md) requires that each check of a project's own
  is a `[[check]]` table of `nuc.toml`, and that `nuc gate` runs every declared check on every run.
- [NUC-checks-run-by-nuc §3](NUC-checks-run-by-nuc.md) has the hooks and CI run the checks by
  `nuc gate`.

So the earlier ADR rests on a kind the record no longer has, and a check that no table declares
breaks clause 2. A project ADR may narrow a `NUC-` clause and must name it in its `Narrows:` field
([NUC-base-is-fixed §1](NUC-base-is-fixed.md)).

## Decision

We will run a check that needs a crate no build of the workspace fetches on instruction, offline,
and declare it in no `[[check]]` table. The decision of the earlier ADR stands; only its ground
moves to the clauses it narrows.

1. **The exception.** A check of this project may need a crate that neither the workspace's
   build nor a clean CI job fetches. Such a check may run only on a human's instruction.
   - The check must run offline.
   - No `[[check]]` table of `nuc.toml` may declare it, and the comment of `nuc.toml` that names
     the project's scripts run on instruction must name it.
   - A `[[check]]` table of `nuc.toml` must run its self-test in `nuc gate`, without the crate it
     needs.
2. **The header.** The header of such a check must name the crate it needs and cite this ADR.
3. **The outside consumer check.** `scripts/check-outside-consumer.sh` is such a check. It needs
   the release of async-snmp that this workspace patches away.
4. **The end.** Such a check ends its exception when the workspace's build or a clean CI job
   fetches the crate it needs. The maintainer must then declare it in a `[[check]]` table of
   `nuc.toml`.

**Out of scope:**

- the scripts of the template that run on instruction, which
  [NUC-checks-run-by-nuc §5](NUC-checks-run-by-nuc.md) decides;
- the project's sensors that cost a full run, which stay undeclared under
  [NUC-checks-run-by-nuc](NUC-checks-run-by-nuc.md) without an ADR;
- how a human fills Cargo's cache before a run;
- the end of the patch of async-snmp, which
  [OPS-async-snmp-vendored-and-patched §14](OPS-async-snmp-vendored-and-patched.md) decides.

## Latitude

None.

## Alternatives considered

- **Move the citations of the earlier ADR in place.** Its context and its first clause rest on the
  three kinds of the removed ADR, which no clause of NUC-checks-run-by-nuc carries. The notes of
  template release v0.16.0 ask a project to supersede such an ADR.
- **In the gate, with the network.** A `[[check]]` table runs the script in `nuc gate`, and the
  script fetches the release of async-snmp from crates.io. A run without a network fails, and so
  does every hook that runs the gate then.
- **Split.** The leg with the patch entry runs offline in `nuc gate`, if Cargo resolves the outside
  workspace from the cache that the workspace's own build fills. Nobody has tried that. The leg
  without the patch entry stays on instruction under a narrowing ADR like this one, or the test of
  the padding stands for it. It needs this ADR anyway, or it gives up the failure without the
  patch entry, and it splits one script into two runs.
- **A sensor.** The script reports and never fails. It loses the failure that
  [OPS-async-snmp-vendored-and-patched](OPS-async-snmp-vendored-and-patched.md) asks for.

## Sources / Prior art

- [NUC-checks-run-by-nuc](NUC-checks-run-by-nuc.md) and
  [NUC-base-is-fixed §1](NUC-base-is-fixed.md).
- The notes of NUC v0.16.0 and v0.17.0, their map from the removed ADR on the checks to
  NUC-checks-run-by-nuc (`git cat-file tag refs/template/v0.17.0`).
- Cargo's `--offline` flag, which refuses to fetch from the network
  (<https://doc.rust-lang.org/cargo/commands/cargo-build.html>, recalled, not fetched).

## Consequences

- Positive: the hooks and CI stay offline, and a run without a network stays green.
- Positive: the check keeps its failure without the patch entry, which G-13 and
  [OPS-async-snmp-vendored-and-patched](OPS-async-snmp-vendored-and-patched.md) ask for.
- Negative: the check runs only when a human remembers it. A change that breaks the outside
  consumer can reach `main` green.
- Negative: a human fills Cargo's cache with the release of async-snmp before the first run.
- Follow-ups: whether the leg with the patch entry can run offline in `nuc gate` from the cache
  the workspace's build fills.

## Enforcement

The table `Outside consumer self-test` of `nuc.toml` runs `scripts/test-check-outside-consumer.sh`,
the script's self-test, in `nuc gate`, without the crate (clause 1).

**Not mechanically decidable:** no script reads which crate a check needs or whether a build
fetches it. The review holds these judgements:

- whether no `[[check]]` table declares such a check, and whether the comment of `nuc.toml`
  names it as run on instruction (clause 1);
- whether a check named on instruction needs a crate that no build of the workspace fetches
  (clause 1);
- whether its header names that crate and cites this ADR (clause 2);
- whether the workspace's build or a clean CI job fetches the crate by now (clause 4).
