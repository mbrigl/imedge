# Ticket: Clippy refuses an unbounded queue or read in the node's code

## What to build

A missing bound on what a peer, device, or client fills was sent back by review in ten tickets of
step 1: the peer link's queue and frames (06, 24, 36), the permits after stop (08), the walk and
the caches (09), the stream floor, the `+` scan, and the page (11), `blockMs` and the sweep (12),
the queue of the metric store (13), the handler pool and the deletion list (30), the USM user
length (34). Each was found by a reader. Part of it a check decides: the calls that build a queue
or read without a limit.

A new `clippy.toml` at the root names in `disallowed-methods` the unbounded constructors and
reads the code of the node uses or could use, such as `tokio::sync::mpsc::unbounded_channel`,
`std::sync::mpsc::channel`, and `std::io::Read::read_to_end` and `read_to_string` on a stream.
A use that is bounded by other means carries an `#[allow]` with its reason. The convention
"Every input from outside names its bound" keeps what the lint cannot see.

## Acceptance criteria

- [ ] Given a crate of the workspace that calls `tokio::sync::mpsc::unbounded_channel` outside its
      tests, when `scripts/check-build.sh` runs, then clippy fails and names the call.
- [ ] Given each existing use the lint finds, when the ticket lands, then it is bounded or carries
      an `#[allow]` whose comment names the bound.
- [ ] Given the self-test of the build script, when it runs, then a case holds the lint's refusal.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes.

## Read first

- Touches: `clippy.toml`, `scripts/check-build.sh`, `scripts/test-check-build.sh`,
  `scripts/fixtures/`, the crates the lint finds
- OPS-rust-stable-cargo, *Decision*; `docs/CONVENTIONS.md`: "Every input from outside names its
  bound", "A check's cases are a table".
- The clippy documentation of `disallowed_methods`, verified for the toolchain of
  `rust-toolchain.toml`.

## Blocked by

- None (can start immediately)

## Mode

unattended: the build script's self-test and clippy decide it; one revert undoes it; it changes no
behaviour of the node. A lint that fires on a test-only use is a wrong result. Stop and hand off
when a use the lint finds needs a bound that changes the node's behaviour on the wire.
