# Ticket: Clippy refuses unchecked arithmetic where a bound is counted

## What to build

The review of ticket 04 of mesh-hardening found an addition that overflows in the count of an
answer's bytes in `crates/imedge-adapter-php-hub/src/stream.rs`: `json_size` gives `usize::MAX` for
an entry it cannot serialize, and the sum then wraps to 0 in a release build, which does not check
overflow, so the entry passes at no cost (lesser 2). It is unreachable today. clippy's lint
`arithmetic_side_effects` would have refused the addition. Over the whole workspace the lint is
noisy. The modules where a sum or a count decides a bound against what a peer, a client, or a file
sends are few, and there it is the check that a mistake a check would have caught asks for
([`AGENTS.md` §5](../../../AGENTS.md#5-quality-bar--definition-of-done)).

The modules that count toward a bound deny the lint, and their arithmetic uses checked or saturating
forms, or carries an `#[allow]` whose reason says why it cannot overflow. These are at least the
byte and entry counts of the change stream's answer (`stream.rs` of the PHP-hub adapter), the counts
of handshakes, passages, and queued bytes of the peer links (`link.rs`), the bounded framing of
`imedge-wire`, and the bounds of a discovery seed and job (`crates/imedge-domain/src/discovery.rs`,
`crates/imedge-app/src/discovery.rs`). The session names each module it covers in the hand-off.
Behaviour stays, except that the overflow found by the review saturates.

## Acceptance criteria

- [ ] Given an unchecked `+` of two `usize` added to a covered module, when `cargo clippy
      --workspace --all-targets --locked -- -D warnings` runs, then it fails at that line.
- [ ] Given an entry whose size counts as `usize::MAX`, when the change stream's answer counts it,
      then a unit test holds that the answer ends before it, as for any entry too large.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/stream.rs`,
  `crates/imedge-adapter-php-hub/src/link.rs`, `crates/imedge-wire/src/`,
  `crates/imedge-domain/src/discovery.rs`, `crates/imedge-app/src/discovery.rs`
- OPS-rust-stable-cargo, *Decision* and *Enforcement*; `clippy.toml` and its header.
- `docs/CONVENTIONS.md`: "Every input from outside names its bound".

## Blocked by

- docs/plan/revision-2026-11-28/12-mapped-and-nat64-addresses-are-judged-in-one-place.md

## Mode

unattended under OPS-claude-code-human-merges clause 8, as it edits the peer links; its review
checks it against the threats of the specification (OPS-claude-code-human-merges clause 9). Clippy
and the unit test decide it, and one revert undoes it. A changed bound shows in the tests of the
stream, the links, and discovery. Stop and hand off when a covered module needs more than a change
of its arithmetic, or when the lint cannot be denied per module.
