# Tests that decide parts of G-4 and G-10 do not cite them, and the report's "Known differences" is narrower than G-4's

**Observed.** Revision ticket 08 of 2026-12-07 changed G-4 and G-10 and read the tests that cite
them. Every citing test still decides its criterion, but some parts are decided by tests that do
not cite it:

- G-4's exception for the records the import leaves out is decided by
  `a_row_the_import_left_out_is_a_known_difference_and_a_file_it_placed_is_not`, which carries no
  `Verifies:` marker. The end-to-end test of SQLite mode in `crates/imedge-hub/tests/compare.rs`,
  which cites G-4, decides it too.
- G-4's exception for the Rust hub's record of its own node is decided only implicitly, by the
  end-to-end tests of `crates/imedge-hub/tests/compare.rs`; no unit test sets `Settings::hubs`.
- G-10's hub half, the forwarding to the Icinga API and the read over REST, is decided by the tests
  of `crates/imedge-hub/tests/traps.rs` in SQLite mode, which cite API-hub-link-drops-deleted-nodes
  and API-versioned-rest-management but not G-10.
- G-4 names four known differences. The comparison's `Report::known` and the report's heading
  "Known differences" hold one of them, the rows the import leaves out; the glossary's *Known
  difference* covers all four.

**Where.** `crates/imedge-app/src/compare.rs` (the test above, `Report::known`, the heading in
`Report::to_markdown`); `crates/imedge-hub/tests/compare.rs`; `crates/imedge-hub/tests/traps.rs`.
