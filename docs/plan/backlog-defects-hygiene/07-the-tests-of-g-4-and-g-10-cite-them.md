# Ticket: The tests that decide G-4 and G-10 cite them, and the report's heading says what it holds

## What to build

Revision ticket 08 of 2026-12-07 changed G-4 and G-10 and read the tests that cite them. Some
parts are decided by tests that do not cite them, and the comparison report's section "Known
differences" holds one of the four known differences of G-4. This ticket takes up the backlog
entry `g-4-g-10-exceptions-decided-by-tests-without-their-marker`, which the commit that filed it
deleted.

By the maintainer's decision of 2026-12-11 the tests get their missing markers, the report's
heading names what it holds, and the specification does not change:

- The unit test `a_row_the_import_left_out_is_a_known_difference_and_a_file_it_placed_is_not` of
  `crates/imedge-app/src/compare.rs` cites G-4.
- The end-to-end tests of `crates/imedge-hub/tests/compare.rs` that cite G-4 already, and decide
  its exception for the Rust hub's record of its own node, say so in the comment above their
  marker.
- The tests of `crates/imedge-hub/tests/traps.rs` that decide the forwarding of a trap to the
  Icinga API or its read over REST cite G-10 beside the ADRs they cite.
- The Markdown report's section of the rows the import leaves out is headed "Rows the import
  leaves out" in place of "Known differences"; its text, the field `Report::known`, and the JSON
  report stay. The manual's list of the report's sections follows.

## Acceptance criteria

- [ ] Given `crates/imedge-app/src/compare.rs`, when the line `Verifies:` above
      `a_row_the_import_left_out_is_a_known_difference_and_a_file_it_placed_is_not` is read,
      then it names G-4.
- [ ] Given `crates/imedge-hub/tests/traps.rs`, when the line `Verifies:` above each test that
      decides the forwarding to the Icinga API or the read over REST is read, then it names G-10;
      the hand-off lists those tests, and the review reads each against G-10.
- [ ] Given the traceability check, when it runs, then it passes.
- [ ] Given a report with a row the import left out, when it is written as Markdown, then its
      section is headed "Rows the import leaves out", and the unit test asserts that heading.
- [ ] Given the manual's chapter on parallel operation and the README's section on the
      comparison, when they name the report's sections, then they name that section by its new
      heading, and neither calls it *Known differences*.
- [ ] Given `docs/SPECIFICATION.md`, when the ticket lands, then it is unchanged.

## Read first

- Touches: `crates/imedge-app/src/compare.rs` (the unit test above, `Report::to_markdown`),
  `crates/imedge-hub/tests/compare.rs` (the comments above the markers at lines 158 and 263),
  `crates/imedge-hub/tests/traps.rs` (the markers from line 529),
  `docs/manual/06-parallel-operation.md` (the list of the report's sections), `README.md` (the
  sentence "listed apart, as *Known differences*" near line 607).
- [NUC-decisions-cite-tests](../../adr/NUC-decisions-cite-tests.md),
  [DAT-central-store-own-schema](../../adr/DAT-central-store-own-schema.md),
  [API-hub-link-drops-deleted-nodes](../../adr/API-hub-link-drops-deleted-nodes.md).
- `docs/SPECIFICATION.md` G-4 and G-10; `docs/GLOSSARY.md` *Known difference*.
- The seam: the lines `Verifies:` as read, the traceability check, and the existing unit test of
  the report.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- Reading the markers, the traceability check, and the unit test decide the criteria; the
  review reads criterion 2 test by test.
- The scope is markers, a comment, one heading, and the manual's line; a wrong result costs one
  revert.
- It touches no specification and nothing that
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md) names, and fits
  under the cap of clause 6.
- A wrong result shows as a red traceability check or a manual that names a heading the report
  lacks; the revert undoes it.
- Stop: when a marker would claim a criterion the test does not decide, the session leaves it out
  and names it in the hand-off; when the heading's change needs a change of G-4, it hands off.
