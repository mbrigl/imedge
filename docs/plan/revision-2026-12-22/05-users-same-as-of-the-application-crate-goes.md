# Ticket: Users::same_as of the application crate goes

## What to build

`imedge_app::traps::Users::same_as` (`crates/imedge-app/src/traps.rs`) has had no caller since
ticket 05 of the spec `protocol-crates` moved the trap receiver into `proto-snmp`, whose `Users`
has a `same_as` of its own. Its hand-off named the function as dead public code, outside that
ticket's touch list. This ticket deletes it, and anything only it used.

## Acceptance criteria

- [ ] Given the workspace, when `cargo build --workspace --all-targets` and
      `cargo clippy --workspace --all-targets` run, then both pass without the function.
- [ ] Given the tests of `imedge-app` and of the SNMP adapter, when they run, then they pass
      unchanged.
- [ ] Given the tree after the change, when `git grep 'same_as' crates/imedge-app` runs, then it
      finds nothing.

## Read first

- Touches: `crates/imedge-app/src/traps.rs`.

## Blocked by

- None (can start immediately)

## Mode

unattended:

- The build and the suite decide its criteria.
- Its scope is one function, and a wrong result costs one revert.
- It touches nothing OPS-claude-code-human-merges keeps with the human.
- A caller missed shows as a build failure.
- The stop: where a caller outside the workspace is named in a document, the session hands off.
