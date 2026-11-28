# Ticket: The Redis form of a stream position leaves the domain

## What to build

`StreamId` of `crates/imedge-domain/src/stream.rs` reads the positions `-`, `+`, `$`, and
`<ms>[-<n>]`. Only `node.streamDbChanges`, which the PHP hub calls, takes `New` (`$`); the compat
RPC refuses it. The type is the Redis form of a stream position on the local socket and the peer
link, not a word of the domain, and `$` is wire knowledge of the PHP hub. The review of ticket 02 of
the design revision of 2026-11-26 left it in the domain (backlog entry of 2026-11-26).
ARC-php-hub-rows-in-adapter keeps the domain free of what a node does only for the PHP hub, and lets
the compat RPC share the Redis-form positions with the adapter.

The Redis form shared by the compat RPC and the PHP-hub adapter moves out of the domain, to
`imedge-wire` beside `INVALID_POSITION` or where the session argues; `$` is read by the PHP-hub
adapter alone. The domain keeps the stream position it orders entries by. What each caller answers
stays, byte for byte.

## Acceptance criteria

- [ ] Given the tree, when `crates/imedge-domain/src/` is searched, then it holds no reading of `-`,
      `+`, or `$` as a position.
- [ ] Given `node.streamDbChanges` asked from `$` over a link, when it answers, then the tests of
      the stream answer as before; given the compat RPC's `getDbStream` asked from `$`, then it
      refuses it as before, and the contract cases pass unchanged.
- [ ] Given the golden stream tests, when they run, then each passes unchanged.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-domain/src/stream.rs`, `crates/imedge-domain/src/lib.rs`,
  `crates/imedge-wire/src/`, `crates/imedge-adapter-compat/src/stream.rs`,
  `crates/imedge-adapter-compat/src/snmp.rs`, `crates/imedge-adapter-php-hub/src/stream.rs`,
  `crates/imedge-contract-tests/src/matcher.rs`
- ARC-php-hub-rows-in-adapter, read in full (its *Out of scope* names the compat RPC's Redis-form
  positions); API-mixed-operation-compatible clause 4.
- Glossary: **Stream position**, **Change stream**.
- `docs/CONVENTIONS.md`: "PHP-hub work in commits of its own".

## Blocked by

- docs/plan/revision-2026-11-28/09-the-own-hubs-are-held-once-and-checked-once.md

## Mode

unattended under OPS-claude-code-human-merges clause 8, as it touches the compatibility contract and
the stream of a peer link; its review checks it against the threats of the specification
(OPS-claude-code-human-merges clause 9). The stream tests, the golden tests, and the contract cases
decide it, and one revert undoes it; it changes nothing on the wire. A changed position shows in
those tests. Stop and hand off when the domain's change stream has to change its own API for the
move.
