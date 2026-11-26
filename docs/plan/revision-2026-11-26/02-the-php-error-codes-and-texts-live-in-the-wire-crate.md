# Ticket: The PHP nodes' error codes and texts live in one place

## What to build

The error codes and texts of the PHP nodes are defined in several crates: `METHOD_FAILED` (32603)
in both `crates/imedge-adapter-compat/src/lib.rs` and `crates/imedge-adapter-php-hub/src/link.rs`,
`CALL_REFUSED` in the PHP-hub adapter, `NO_SUCH_TARGET` in `imedge-wire`, and the Redis text of an
invalid stream position three times (`compat/src/stream.rs`, `compat/src/snmp.rs`,
`php-hub/src/stream.rs`). The parsing of the positions `$`, `+`, and `-` is written in both
`compat/src/stream.rs` and `php-hub/src/stream.rs`. Ticket 07 re-recorded 11 contract cases to
negative codes and back to the PHP node's positive ones, and the review of ticket 30 named the
second `METHOD_FAILED` (smell: logic written a second time).

Every code and error text of the PHP nodes moves into `imedge-wire`, which both adapters use
already (ARC-php-hub-rows-in-adapter §3); the position parsing of the change stream moves to one
function there or in `imedge-domain`'s `stream.rs`. Nothing changes on the wire.

## Acceptance criteria

- [ ] Given the workspace, when `git grep -n '32603\|-32003\|-32004'` runs over `crates/*/src`,
      then each code is defined once, in `imedge-wire`.
- [ ] Given the invalid-position text, when the source is searched, then it is defined once.
- [ ] Given the contract suite and the mesh tests, when they run, then every case passes unchanged.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes.

## Read first

- Touches: `crates/imedge-wire/src/jsonrpc.rs`, `crates/imedge-adapter-compat/src/`,
  `crates/imedge-adapter-php-hub/src/link.rs`, `crates/imedge-adapter-php-hub/src/stream.rs`,
  `crates/imedge-domain/src/stream.rs`
- `docs/CONVENTIONS.md`: "PHP-hub work in commits of its own".

## Blocked by

- None (can start immediately)

## Mode

unattended: the contract cases and the mesh tests decide it; a refactor without a change on the
wire, undone by one revert; no ADR or credential is touched. A changed contract case means a
wrong result. Stop and hand off when a code turns out to differ between the local socket and the
peer link on purpose.
