# Ticket: A sensor names a paragraph or list item of Markdown that stops mid-sentence

## What to build

Ticket 03 of the spec `async-snmp-from-its-release` (e91a0330) rewrote the bullet of the outside
consumer check in the README's *Build, Test & Run* section. The bullet ended in "which Cargo's
automatic gc should trim", without its full stop. The rest of the sentence was lost in the edit.
The shared review of the branch found it, and 240f2f95 fixed it. No check reads whether prose
ends a sentence.

This ticket adds a sensor of the project. It names each paragraph and each list item of a tracked
Markdown file whose last line does not end a sentence. Such a line ends in neither `.`, `?`, `!`,
`:`, `;`, nor in one of them followed by a closing `)`, `*`, `` ` ``, `"`, or `]`. The sensor
skips fenced code, tables, headings, HTML comments, link definitions, and the block quotes of a
draft. Like every sensor, it reports and fails nothing (NUC-checks-run-by-nuc §4). Whether it
becomes a check is the maintainer's to decide, once its count of findings on the tree shows its
noise.

## Acceptance criteria

- [ ] Given the README of e91a0330, when the sensor runs on it, then it names the bullet of the
      outside consumer check, with its file and line.
- [ ] Given the cases of the sensor's table (a paragraph cut short, a list item ending in `:`, a
      fenced block, a table row, a heading, a sentence ending in `` `x`. ``), when its self-test
      runs, then each case gives the expected key.
- [ ] Given today's tree, when the sensor runs, then the hand-off names its count of findings, and
      the tree's prose that it names is fixed in the same change or listed as noise with its reason.

## Read first

- Touches: a new `scripts/sensor-*.sh` and its self-test with its table under `scripts/fixtures/`,
  `nuc.toml` (the declaration of the self-test), `CONTRIBUTING.md` where it lists the sensors.
- `docs/CONVENTIONS.md`: *A check's cases are a table*, *A self-test asserts what it builds*.
- NUC-checks-run-by-nuc §4; `scripts/sensor-test-hooks.sh` as the golden path of a project sensor.

## Blocked by

- None (can start immediately)

## Mode

unattended

Review: shared. It touches none of the parts OPS-claude-code-splits-reviews §8 names.

- **A test decides it:** the sensor's self-test and its table.
- **Isolated:** a new script, its self-test, and its declaration. A wrong result costs one revert.
- **The harness:** it touches nothing the maintainer keeps, and it is one ticket of the cap.
- **Noticed and undone:** a case of the table that gives another key fails the self-test; the
  revert undoes the sensor.
- **The stop:** the session hands off when the sensor names more than 50 lines of today's tree
  that end no sentence by design, since a rule with that much noise is the maintainer's to weigh.
