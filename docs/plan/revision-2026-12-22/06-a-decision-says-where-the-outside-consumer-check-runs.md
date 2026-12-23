# Ticket: A decision says where the outside consumer check runs

## What to build

`scripts/check-outside-consumer.sh` shows G-13 and
[OPS-consumers-name-async-snmp-patch](../../adr/OPS-consumers-name-async-snmp-patch.md): an
outside workspace builds the protocol crates with the patch entry of async-snmp and passes the
test of the padding, and fails without it. It fails on what breaks those rules, so it is a check.
It runs on instruction, named on an `# On instruction:` line of `scripts/check-all.sh`. Its leg
without the patch needs the release async-snmp 0.18.1 in Cargo's cache, which neither this
workspace's build nor a clean CI job downloads, and it runs offline.
[NUC-checks-are-bash §7](../../adr/NUC-checks-are-bash.md) names three kinds of script that run
on instruction, and a check is none of them. The first review of ticket 06 of the spec
`protocol-crates` sent back its header, which cited that clause as an allowance (must-fix 2).
The hand-off of the branch left the choice to the maintainer.

The session interrogates the human by the skill `propose-adr` and writes the ADR the human
chooses, or none. The ways known so far:

- **In the runner, with the network.** `scripts/check-all.sh` runs the script, and the script may
  fetch the release of async-snmp from crates.io. A run without a network fails, and so do the
  hooks then.
- **A project ADR narrows the clause.** It adds a fourth kind for this project: a check that
  needs a crate no build of the workspace fetches, named in its `Narrows:` field
  ([NUC-base-is-fixed §1](../../adr/NUC-base-is-fixed.md)).
- **Split.** The leg with the patch runs offline in the runner, if Cargo resolves the outside
  workspace from the cache that the workspace's own build fills, which nobody has tried. The leg
  without the patch stays on instruction under a narrowing ADR, or the test of the padding stands
  for it.
- **A sensor.** It reports and never fails. It loses the failure that
  OPS-consumers-name-async-snmp-patch asks for.

## Acceptance criteria

- [ ] Given the human's choice, when the session ends, then a `proposed` ADR records it with
      every way above as an alternative, or the hand-off says why none is needed.
- [ ] Given the choice, when `scripts/check-all.sh` runs, then `scripts/check-docs.sh` passes on
      the rule `docs/check-lists`, and the header of the script names the decision.

## Read first

- Touches: `scripts/check-outside-consumer.sh` (header), `scripts/check-all.sh` (its line),
  `docs/ARCHITECTURE.md` (*Outside consumer*), `README.md` (*Outside consumer*), `CONTRIBUTING.md`
  (the line on `check-outside-consumer.sh`), `docs/adr/`.
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md),
  [NUC-base-is-fixed §1](../../adr/NUC-base-is-fixed.md),
  [OPS-consumers-name-async-snmp-patch](../../adr/OPS-consumers-name-async-snmp-patch.md).
- The skill `propose-adr`.

## Blocked by

- None (can start immediately)

## Mode

with the human: the decision is the human's, and the skill `propose-adr`
interrogates the human first.
