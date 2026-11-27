# Ticket: A test holds that no measurement reaches a peer link

## What to build

DAT-metrics-stay-local §4 says that measurements never travel to the hub, and its *Enforcement*
asks for a test that no measurement reaches a peer link. No such test exists: the tests that cite
the ADR hold the channel, the batches, and the files of the metric store, and
`only_the_nodes_own_hub_changes_a_metric_store_over_a_link` holds who may change a store, not
what crosses a link.

The ticket adds a test that runs an edge node with a peer link and a target that answers, lets it
poll and store measurements, and asserts that no message on the link carries a measurement: only
the calls and the change stream entries the PHP hub reads. The test cites DAT-metrics-stay-local
with `Verifies:`.

## Acceptance criteria

- [ ] Given an edge node joined to a peer over a link and polling a target, when measurements are
      stored, then no message the node sends over the link carries a measured value, and a test
      cites DAT-metrics-stay-local.
- [ ] Given a change that sends a measurement over the link, when the test runs, then it fails.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes.

## Read first

- Touches: `crates/imedge-node/tests/`, possibly `crates/imedge-adapter-php-hub/tests/`
- DAT-metrics-stay-local, *Decision* and *Enforcement*; the peer link tests of
  `crates/imedge-node/tests/peer_links.rs` and `crates/imedge-node/tests/compat_over_links.rs` as
  the golden path; `docs/CONVENTIONS.md`: "A test orders by events, not by the clock".

## Blocked by

- None (can start immediately)

## Mode

unattended: a test decides it; a test only, undone by one revert. A test that passes when a
measurement is sent over the link is a wrong result, which the second criterion catches. Stop and
hand off when the link offers no seam to observe what it sends without a change outside the tests.
