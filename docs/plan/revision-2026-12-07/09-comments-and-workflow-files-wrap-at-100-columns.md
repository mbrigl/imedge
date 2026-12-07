# Ticket: A check holds comments of code and the workflow files to 100 columns

## What to build

`scripts/check-docs.sh` holds Markdown prose to 100 columns (`docs/prose-width`), and rustfmt holds
Rust code to its width. Nothing holds the comments of Rust, the docstrings of Python, or the YAML
of the workflows, and rustfmt wraps no comment on stable Rust. Reviewers measured these lines by
hand, with `awk`, and sent them back in tickets 02 (twice), 07 (twice), 09, 13, 16, 20, and 21
(twice) of the hub. Review 07-2 says outright that "a check would have caught" one.

No document states that those files wrap at 100 columns. The ticket first asks the maintainer to
decide that rule. Then it builds a check of the project:

- lines of comments and doc comments in `.rs` files, and of comments and docstrings in `.py`
  files, end by column 100;
- lines of `.github/workflows/*.yml` end by column 100;
- a line that cannot break, such as a URL alone or a string a test compares, may pass, as the
  prose rule of `check-docs.sh` lets a link stand alone;
- the check reads the lines a change adds, or the whole tree, as the session argues in the
  hand-off.

Its cases stand in a table under `scripts/fixtures/`, and its self-test reads them. The check runs
in `scripts/check-all.sh`, and the existing long lines are wrapped in commits of their own.

## Acceptance criteria

- [ ] Given a fixture with a Rust doc comment of 101 columns, when the check runs, then it fails
      and names the file and line with its key.
- [ ] Given a fixture with a URL alone on a comment line of 120 columns, when the check runs, then
      it passes.
- [ ] Given this repository after the change, when `scripts/check-all.sh` runs, then the check
      passes.
- [ ] Given `docs/CONVENTIONS.md` or `CONTRIBUTING.md`, when it is read, then it states the
      maintainer's rule once, and the check cites it.

## Read first

- Touches: `scripts/` (a new check, its self-test, and its table under `scripts/fixtures/`),
  `scripts/check-all.sh`, `CONTRIBUTING.md`, the files whose comments the check sends back
- `scripts/check-docs.sh`, its rule `docs/prose-width`, as the pattern.
- `docs/CONVENTIONS.md`: "A check's cases are a table", "A self-test asserts what it builds".

## Blocked by

- None (can start immediately)

## Mode

with the human: the width of comments is a rule no document states yet, and the maintainer
decides it first. Once decided, the check may be built unattended; the session hands off when the
wrap of existing lines needs more than mechanical changes.
