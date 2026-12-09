# Ticket: The width check reads the comments of shell, TOML, and proto files

## What to build

`scripts/check-width.sh` holds the comment lines of `.rs` files, the comment and docstring lines
of `.py` files, and every line of the workflows to 100 columns. It reads no comment of a `.sh`,
`.toml`, or `.proto` file. Reviewers still measure those by hand, and they still find long lines:

- the second review round of pull request #9 found nine comment lines of proto, TOML, and shell
  files past column 100 that no check read (fixed in c790f7a1);
- the third review round of ticket 07 of the revision of 2026-12-07 found lines over 100 columns
  in `scripts/sensor-mutants.sh`;
- `lab/imedge/entrypoint.sh` landed with three comment lines over 100 columns in pull request #12,
  after any review.

The check extends to the comment lines of those three kinds of file, by the rule it already
applies: a longer line passes only where it cannot break. Many shell scripts under `scripts/` are
the template's, and the project carries them unchanged (`CONTRIBUTING.md`, the layout). Some of
them hold comments over 100 columns, `scripts/check-docs.sh` six of them. The session lays before
the maintainer which files the check reads:

- every tracked file of the three kinds, the template's included, which the project then rewraps
  and which a take-up of the next release may undo;
- the project's own files only, with the template's files excluded by the exclusion table the
  check already reads;
- or none, with the reason in the check's header.

Whether the code lines of shell scripts are held too is part of the same choice.

A `# shellcheck` directive holds spaces, so under the rule of the check a long one would fail.
Letting it pass, as criterion 3 asks, is a new exception to the rule, and the check's header names
it as one.

## Acceptance criteria

- [ ] Given the maintainer's choice, when `scripts/check-width.sh` runs on the tree, then it
      passes, and every comment line of each file the choice names is at most 100 columns or
      cannot break.
- [ ] Given a `#` comment line of 101 columns with a space in a `.sh` or `.toml` file, or a `//`
      comment line in a `.proto` file, of a kind the choice names, when the check runs, then it
      fails with the key `[width/<kind>:wide]` of the file's kind; each is a row of
      `scripts/fixtures/check-width.txt`.
- [ ] Given a shebang, a `# shellcheck` directive, or a URL alone on a comment line, when the
      check runs, then the line passes.
- [ ] Given the header of `scripts/check-width.sh`, when it is read, then it names the kinds of
      file it reads, those it leaves out, and the exception for a shellcheck directive.

## Read first

- Touches: `scripts/check-width.sh`, `scripts/test-check-width.sh`,
  `scripts/fixtures/check-width.txt`, and the comment lines it rewraps.
- The header of `scripts/check-width.sh`: the rule stands there alone, by the maintainer's decision
  on pull request #8 (0a8ae0dd).
- `docs/CONVENTIONS.md`: *A check's cases are a table*.
- [NUC-checks-are-bash](../../adr/NUC-checks-are-bash.md): header, *Decision*, *Enforcement*.

## Blocked by

- None (can start immediately)

## Mode

with the human: the choice widens a rule the maintainer set in the check's header, and it decides
whether the project rewraps files the template ships.
