# OPS-outside-consumer-check-on-instruction: A check that needs a crate no build of the workspace fetches runs on instruction, offline

- **Status:** 🟢 accepted
- **Date:** 2026-12-23
- **Deciders:** Project maintainer
- **Applies to:** `scripts/check-outside-consumer.sh`, its `# On instruction:` line in `scripts/check-all.sh`, and every check of this project that needs a crate no build of the workspace fetches
- **Narrows:** NUC-checks-are-bash §3, NUC-checks-are-bash §5, NUC-checks-are-bash §6, NUC-checks-are-bash §7

## Context

G-13 asks that a workspace outside this repository builds the protocol crates at a pinned
revision. [OPS-consumers-name-async-snmp-patch](OPS-consumers-name-async-snmp-patch.md) asks that
such a workspace patches async-snmp with this repository's copy. `scripts/check-outside-consumer.sh`
shows both. It builds the protocol crates in an outside workspace with the patch entry and runs the
test of the padding there. It then holds that the same workspace fails without the patch entry. It
fails on what breaks those rules, so it is a check, not a sensor.

Its leg without the patch entry needs the release async-snmp 0.18.1 in Cargo's cache. Neither this
workspace's build nor a clean CI job downloads that release, since the workspace patches it away.
The script runs offline, by `--offline`, so nothing fetches it either. In CI and on a fresh clone
the leg cannot run.

[NUC-checks-are-bash §7](NUC-checks-are-bash.md) names three kinds of script that run only on a
human's instruction: a sensor that reads what only the host holds, a sensor whose one run costs a
full run of the checks or more, and a script that changes the repository. A check is none of them.
The script nevertheless stood on an `# On instruction:` line of `scripts/check-all.sh`, and its
header cited that clause as an allowance. The first review of ticket 06 of the spec
`protocol-crates` sent that header back. The maintainer chose this narrowing on 2026-12-23.

A project ADR may narrow a `NUC-` clause and must name it in its `Narrows:` field
([NUC-base-is-fixed §1](NUC-base-is-fixed.md)).

## Decision

We will run a check that needs a crate no build of the workspace fetches on instruction. It is a
fourth kind beside the three of [NUC-checks-are-bash §7](NUC-checks-are-bash.md).

1. **The fourth kind.** A check of this project may need a crate that neither the workspace's
   build nor a clean CI job fetches. Such a check may run only on a human's instruction.
   - The check must run offline.
   - `scripts/check-all.sh` must name it on an `# On instruction:` line.
   - Its self-test must run in `scripts/check-all.sh`, without the crate it needs.
2. **The header.** The header of such a check must name the crate it needs and cite this ADR.
3. **The outside consumer check.** `scripts/check-outside-consumer.sh` is a check of the fourth
   kind. It needs the release of async-snmp that this workspace patches away.
4. **The end.** The maintainer must move a check of the fourth kind into `scripts/check-all.sh` once
   the workspace's build or a clean CI job fetches the crate it needs.

**Out of scope:**

- the other kinds of clause 7, which [NUC-checks-are-bash §7](NUC-checks-are-bash.md) keeps;
- how a human fills Cargo's cache before a run;
- the end of the patch of async-snmp, which
  [OPS-consumers-name-async-snmp-patch §4](OPS-consumers-name-async-snmp-patch.md) decides.

## Latitude

None.

## Alternatives considered

- **In the runner, with the network.** `scripts/check-all.sh` runs the script, and the script
  fetches the release of async-snmp from crates.io. A run without a network fails, and so does
  every hook that runs the list then.
- **Split.** The leg with the patch entry runs offline in the runner, if Cargo resolves the outside
  workspace from the cache that the workspace's own build fills. Nobody has tried that. The leg
  without the patch entry stays on instruction under a narrowing ADR like this one, or the test of
  the padding stands for it. It needs this ADR anyway, or it gives up the failure without the
  patch entry, and it splits one script into two runs.
- **A sensor.** The script reports and never fails. It loses the failure that
  [OPS-consumers-name-async-snmp-patch](OPS-consumers-name-async-snmp-patch.md) asks for.
- **No decision.** The header keeps citing a clause that does not allow it, and each review sends
  it back.

## Sources / Prior art

- [NUC-checks-are-bash §7](NUC-checks-are-bash.md) and [NUC-base-is-fixed §1](NUC-base-is-fixed.md).
- The first review of ticket 06 of the spec `protocol-crates`, must-fix 2, and the hand-off of its
  branch, which left the choice to the maintainer.
- Cargo's `--offline` flag, which refuses to fetch from the network
  (<https://doc.rust-lang.org/cargo/commands/cargo-build.html>, recalled, not fetched).

## Consequences

- Positive: the hooks and CI stay offline, and a run without a network stays green.
- Positive: the check keeps its failure without the patch entry, which G-13 and
  [OPS-consumers-name-async-snmp-patch](OPS-consumers-name-async-snmp-patch.md) ask for.
- Negative: the check runs only when a human remembers it, as the other scripts of clause 7 do. A
  change that breaks the outside consumer can reach `main` green.
- Negative: a human fills Cargo's cache with the release of async-snmp before the first run.
- Follow-ups: whether the leg with the patch entry can run offline in the runner from the cache
  the workspace's build fills.

## Enforcement

The rule `docs/check-lists` of `scripts/check-docs.sh` fails on a script under `scripts/` that
`scripts/check-all.sh` neither runs nor names on an `# On instruction:` line (clause 1). Its
self-test cites [NUC-checks-are-bash](NUC-checks-are-bash.md). `scripts/check-all.sh` runs
`scripts/test-check-outside-consumer.sh`, the script's self-test, which runs without the crate
(clause 1).

**Not mechanically decidable:** no script reads which crate a check needs or whether a build
fetches it. The review holds these judgements:

- whether a check named on instruction needs a crate that no build of the workspace fetches
  (clause 1);
- whether its header names that crate and cites this ADR (clause 2);
- whether the workspace's build or a clean CI job fetches the crate by now (clause 4).
