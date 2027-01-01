# OPS-uncached-crate-check-runs-offline: A check that needs a crate no build of the workspace fetches runs on instruction, offline, and no table declares it

- **Status:** 🟢 accepted
- **Date:** 2026-12-31
- **Deciders:** Project maintainer
- **Applies to:** the comment of `nuc.toml` that names the project's scripts run on instruction, and every check of this project that needs a crate no build of the workspace fetches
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

The exception was first made for one check, `scripts/check-outside-consumer.sh`. G-13 asks that a
workspace outside this repository builds the protocol crates at a pinned revision. The script
builds them in such a workspace. While this workspace patched async-snmp with a copy of its own,
the script also held that the outside workspace fails without the patch entry. That leg needed the
release async-snmp 0.18.1 in Cargo's cache, which no build of this workspace fetched.

The first record of the exception placed that check as a fourth kind beside three kinds of script
that the template's earlier ADR on the checks ran on instruction. The template replaced that ADR
by [NUC-checks-run-by-nuc](NUC-checks-run-by-nuc.md), which does not carry those kinds. The
exception was then grounded on the clauses it narrows, with no change to its decision.

Since [OPS-async-snmp-released-unpatched](OPS-async-snmp-released-unpatched.md), the workspace
builds on the release of async-snmp with no patch. The outside consumer check needs no crate the
build lacks. Its exception ended under clause 3, and a `[[check]]` table declares it. The exception
covers no check of this project today.

On 2026-12-31, for ticket 02 of the design revision of 2026-12-30, the maintainer kept the
exception for a later check that needs such a crate. No clause names the outside consumer check or
the patch of async-snmp any more.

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
- **Name the outside consumer check as such a check.** An earlier record named
  `scripts/check-outside-consumer.sh` as a check under the exception. It needed the release of
  async-snmp that the workspace then patched away. The patch ended, the check needs no crate the
  build lacks, and a `[[check]]` table declares it under clause 3.
- **Leave the end of the patch out of scope.** An earlier record left the end of the patch of
  async-snmp to the ADR on the copy. With the patch gone, this decision needs no word on it.
  [OPS-async-snmp-released-unpatched](OPS-async-snmp-released-unpatched.md) decides the release.
- **A fourth kind of script run on instruction.** The first record placed the check beside three
  kinds that the template's earlier ADR on the checks ran on instruction. Its other kinds stayed
  with that ADR. [NUC-checks-run-by-nuc](NUC-checks-run-by-nuc.md) does not carry those kinds, so
  the exception narrows its clauses 2 and 3 instead.
- **Move the citations of the first record in place.** Its context and its first clause rested on
  the three kinds, which no clause of NUC-checks-run-by-nuc carries. The notes of template release
  v0.16.0 ask a project to supersede such an ADR.
- **No decision.** The header of the check would cite a template clause that does not allow it, and
  each review would send it back.
- **Split the outside consumer check.** Its leg with the patch entry might have run offline in
  `nuc gate` from the cache the workspace's build fills. Nobody tried that. The leg without the
  patch entry still needed an ADR like this one, and one script would have run in two places. The
  end of the patch made the question moot.

## Sources / Prior art

- [NUC-checks-run-by-nuc](NUC-checks-run-by-nuc.md) and
  [NUC-base-is-fixed §1](NUC-base-is-fixed.md).
- Cargo's `--offline` flag, which refuses to fetch from the network
  (<https://doc.rust-lang.org/cargo/commands/cargo-build.html>, recalled, not fetched).
- The notes of NUC v0.16.0 and v0.17.0, their map from the removed ADR on the checks to
  NUC-checks-run-by-nuc (`git cat-file tag refs/template/v0.17.0`).
- The *Consequences* of [OPS-async-snmp-released-unpatched](OPS-async-snmp-released-unpatched.md)
  on the outside consumer check.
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
