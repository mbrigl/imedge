---
name: setup-project
description: Set a project up from this template interactively, one question at a time, through the steps of TEMPLATE-SETUP.md. Use when TEMPLATE-SETUP.md exists and the human starts or initialises a project, or asks to write its specification from the beginning.
---

# Set the project up

The steps and what each one decides are [`TEMPLATE-SETUP.md`](../../../TEMPLATE-SETUP.md); the
rules on ADRs are
[NUC-decisions-are-proposed-then-accepted](../../../docs/adr/NUC-decisions-are-proposed-then-accepted.md),
[NUC-adrs-are-named-by-category](../../../docs/adr/NUC-adrs-are-named-by-category.md), and
[NUC-base-is-fixed](../../../docs/adr/NUC-base-is-fixed.md). This skill is the order of the
conversation and states no rule of its own
([NUC-procedures-are-skills §3](../../../docs/adr/NUC-procedures-are-skills.md)).

## How the conversation runs

- One question at a time, each with what it decides and a proposal drawn from what the human has
  said so far. Write only what the human confirmed; a proposal they did not answer is not an
  answer.
- What the human does not know yet is not invented: it goes into the specification's
  *Assumptions*, or stays an open question in the conversation until it is answered.
- Commit after each step, so the walk can stop anywhere.
  - The walk is one branch, `chore/setup`, since every step works inside what the earlier ones
    wrote.
  - It reaches `main` by one pull request. A complex project lands it before step 7, as
    [A complex project](../../../TEMPLATE-SETUP.md#a-complex-project) says.
  - Steps 5 to 7 follow once the human has reviewed the ADRs of step 4
    ([NUC-decisions-are-proposed-then-accepted §3](../../../docs/adr/NUC-decisions-are-proposed-then-accepted.md)
    and
    [NUC-decisions-are-proposed-then-accepted §4](../../../docs/adr/NUC-decisions-are-proposed-then-accepted.md)).
- A later session resumes from the tree:
  - The profile is read from the team and the work in the specification's *Constraints* and the
    assets in its *Threats*. While those are unwritten, it is asked again.
  - `.agents/skills/setup-project/setup.sh` `--open` lists
    what is still open of steps 1, 3, 5, and 7, and each required role without its accepted ADR.
    Where the host adapter is kept, its `.github/scripts/setup.sh` `--open` lists step 6.
  - The *Problem*, *Mission*, *Vision*, and *Strategy* of the specification are read from the
    tree, since their scaffold carries no `…` to find.
  - The founding decisions already taken are the ADRs of step 4 in `docs/adr/`.
  - Whether the repository settings are set, ask the human.
- In an existing project, steps 2 and 3 run as the adoption of the
  [`normalize`](../normalize/SKILL.md) skill, and this walk resumes with step 4 for what no
  record of the project decides yet.

## 1. The profile

Ask whether the project is small or complex, and propose one. The signals are the first sentence
of [A small project](../../../TEMPLATE-SETUP.md#a-small-project) and of
[A complex project](../../../TEMPLATE-SETUP.md#a-complex-project). For a small one, a signal is
also work that fits a session and one agent. Each later step then takes the path that section
says.

The profile is a starting point, not a record: the harness and the toolchain grow when the work
does.

## 2. Identity and the base

Step 1: ask for the four values of the identity and apply them.

Step 2: take each `NUC-` ADR in the order step 2 of the setup file gives. Say in two sentences
what it decides and what it costs this project in the light of the profile. The base is
accepted as a whole by the release the README names, so nothing is applied. A wish to change a
clause becomes an ADR of the project that narrows it.

Between the two, walk the human through the repository settings as step 1 of the setup file
says: the profile and the number of maintainers decide whether the Code Owners review is on.
Then walk through what the sensor it names reports, run on the human's instruction.

## 3. The specification

Step 3 is written with the human into
[`docs/SPECIFICATION.md`](../../../docs/SPECIFICATION.md), section by section in the order of the
scaffold. Each section is drafted from the answers, shown, and written once confirmed:

1. **Problem:** for whom it is painful or missing, what they do today instead, and what evidence
   says it is worth solving now. Nothing below is drafted before this is confirmed.
2. **Mission, Vision, Strategy:** two or three candidate wordings each, the human chooses or
   rewrites; in a small project one sentence each is enough.
3. **Goals:** for each, the trigger and the response, *When <trigger>, the system shall
   <response>*, and how a test would decide it; numbered from 1 as `G-n`.
4. **Quality goals:** the few properties that decide between designs, in priority order, each
   with a measure that would settle a disagreement; numbered from 1 as `Q-n`.
5. **Non-goals:** what a reader would expect the project to do that it will not.
6. **Constraints:** platforms, standards, systems to work with, limits of time, budget, and team.
7. **Threats:** the assets, who threatens them, the trust boundaries, and what the system must
   never do; each prohibition a test can decide becomes a `Q-n` as well.
8. **Assumptions:** what the answers above took for granted, collected along the way.

The terms that came up go into [`docs/GLOSSARY.md`](../../../docs/GLOSSARY.md), and the four
documents of `docs/` get the project's name in their title.

## 4. The founding decisions

Step 4 takes one decision at a time through [`propose-adr`](../propose-adr/SKILL.md), weighed
against the specification just written:

- Propose the simplest fitting concepts.
- The human chooses.
- Each choice is an ADR
  ([NUC-decisions-are-proposed-then-accepted §3](../../../docs/adr/NUC-decisions-are-proposed-then-accepted.md)).

Beside the environment, ask whether the project keeps a Dev Container at all. Without one,
[NUC-container-hides-host-daemon §1](../../../docs/adr/NUC-container-hides-host-daemon.md) binds
nothing, as the setup file says. For the harness, ask whether agents are to work tickets in
parallel. If so, the ADR takes the catalogue's form *Parallel tickets under a cap* and names the
command that starts each agent without a human.

## 5. The remaining steps

Steps 5 to 7 as the setup file says, asking only what the human has to decide: the commands of
the README, the toolchain's setup steps in the CI job, and any matrix. The
golden path of step 7 is a session of its own; in a complex project it is the tracer bullet of
the first spec, planned through [`plan-feature`](../plan-feature/SKILL.md).

## 6. Close

Run `.agents/skills/setup-project/setup.sh --close`, which removes the setup file with everything
that exists for it, this skill and its pointer included, and then, where the host adapter is kept,
its `.github/scripts/setup.sh --close`. Then run `nuc gate`: its rules `docs/`
name what the walk left behind.
