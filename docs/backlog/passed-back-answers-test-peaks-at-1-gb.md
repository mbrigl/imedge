# A test of the passed-on answers takes about 250 MB of memory

**Observed.** The test of the bound on passed-on answers relays three requests, has the peer
answer each with three eighths of `QUEUED_AT_MOST`, 24 MiB, and holds two of them in the hub
link's queue. Each answer lives at once as the peer's string, its JSON, its frame, and the node's
read and queued copies, so the test peaks at about 250 MB, about 6 s in a debug build. With the
link bounds at 256 MiB and answers of 96 MiB it peaked at about 1 GB; ticket 04 of the
mesh-hardening plan lowered the bounds to 64 MiB. On a small CI runner, or beside the other tests
of the crate, it may still run short of memory. A test-only lower bound of the share would let the
test pass it with small answers. Found by the re-review of branch fix A of 2026-11-27.

**Where.** `crates/imedge-adapter-php-hub/tests/links.rs`
(`answers_passed_back_to_a_slow_hub_are_refused_beyond_their_bound_and_the_link_stays`) and
`PASSED_ON_ANSWERS_QUEUED_AT_MOST` in `crates/imedge-adapter-php-hub/src/link.rs`.
