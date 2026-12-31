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
draft.

The maintainer decided on 2026-12-31 to pursue the sensor, with the kinds of noise its first run
counted skipped: the fields of an ADR's header, paragraphs wholly in bold, items of lists of
sources and references, placeholders of forms, and other kinds the session judges noise by
design. The sensor also skips:

- a field of an ADR's header, a list item `- **Field:** …` above the file's first heading of
  level 2;
- a paragraph wholly in bold, such as a line that heads a part of an ADR's *Decision*;
- an item of a list of sources or references: each item under a heading that names *Sources*,
  *References*, *Prior art*, or *Quellen*, and anywhere an item or a paragraph that is only links,
  addresses, or paths, each with a caption ending in `:` at most;
- a placeholder of a form, a last line that holds `<…>` or `…`;
- an item that names a revision alone, a name and a commit hash. The session judged this kind
  noise by design; the maintainer did not name it.

Like every sensor, it reports and fails nothing (NUC-checks-run-by-nuc §4). Whether it
becomes a check is the maintainer's to decide, once its count of findings on the tree shows its
noise.

## Acceptance criteria

- [ ] Given the README of e91a0330, when the sensor runs on it, then it names the bullet of the
      outside consumer check, with its file and line.
- [ ] Given the cases of the sensor's table (a paragraph cut short, a list item ending in `:`, a
      fenced block, a table row, a heading, a sentence ending in `` `x`. ``, and each skip, both
      the line it skips and the like line it names), when its self-test runs, then each case
      gives the expected key.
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
- **The stop:** the session hands off when, after the skips of *What to build*, the sensor still
  names more than 50 lines of today's tree that end no sentence by design, since a rule with that
  much noise is the maintainer's to weigh. It then writes the new count and its kinds below and
  does not land the sensor.

## Where it stands

The stop fired on 2026-12-31, and the session handed off without landing the sensor.

- **The sensor.** A draft `scripts/sensor-sentence-ends.sh` reads the rule of *What to build* as
  written. Its self-test reads a table of 32 cases, each of the ticket's among them, and every case
  gives its expected key. On a copy of the README of e91a0330, it names the bullet of the outside
  consumer check as `README.md:102` (criterion 1), and 12 other lines of that README.
- **Today's tree.** At 008ed741, the sensor names 431 lines of 148 Markdown files. None of them
  is prose cut short. Each ends no sentence by design:
  - 262 fields of an ADR's header: *Status*, *Date*, *Deciders*, *Applies to*, *Supersedes*,
    *Narrows*, and *Role*. 93 of them stand in the template's `NUC-` ADRs and in
    `docs/adr/template.md`.
  - 64 items of a list of sources or references, a link or an address with a caption.
  - 36 lines in bold that head a part of an ADR's *Context* or *Decision*.
  - 28 placeholders and fields of the template's forms under `.agents/skills/`: the hand-off, the
    ticket, and the feature spec.
  - 9 items of the README's lists of the prerequisites and of *Build, Test & Run*, which end
    without a full stop by their style.
  - 6 fields of the tickets under `docs/plan/`, such as *None (can start immediately)* and
    *unattended*.
  - 26 others: the captions of the mirrors under `schema/php-hub/`, the legends of the status
    marks, the headers of the German references, the contact of `CODE_OF_CONDUCT.md`, and the lists
    of source paths in the ADRs.
- **The decision taken.** On 2026-12-31 the maintainer decided to pursue the sensor with the
  skips of *What to build*, and to measure the noise again.
- **The decision then left.** The maintainer weighed whether the rule is worth that noise, and in
  which form. A sensor that skips the header fields and the lines wholly in bold still names about
  130 lines. A sensor that reads paragraphs alone, and no list item, misses the bullet of criterion
  1.
- **The draft.** The script, its self-test, and its table are not on the branch. A session that
  takes the ticket up again rebuilds them from *What to build* and the kinds above.
