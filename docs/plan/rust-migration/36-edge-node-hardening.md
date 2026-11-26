# Ticket: Close the edge node's operational gaps the backlog names before step 1 ends

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

The maintainer asked on 2026-11-26 to finish everything step 1 needs. Four backlog entries name
gaps of a running edge node that a production rollout would meet:

- `docs/backlog/node-stop-leaves-its-rrdcached.md`: a node stopped by SIGTERM outside systemd
  leaves its store's rrdcached running and the next start fails.
- `docs/backlog/peer-link-unbounded-queue-and-frame.md`: a peer link queues without bound and a
  frame may claim about 1 GB.
- `docs/backlog/silent-target-reports-a-busy-slot-every-poll.md`: a silent target logs a warning
  every 10 s per target.
- `docs/backlog/tcp-stop-test-flaky-under-load.md`: a timing test fails under load.

Each is fixed with a test at the seam the entry names, and its backlog entry is deleted. The
bounds of the peer link stay above what the change stream needs (answers of up to 10,000 entries)
and what the PHP hub sends, checked against the PHP hub in the Dev Container. A link that exceeds
them ends with a log line naming the peer, and reconnects as any broken link does.

## Acceptance criteria

- [ ] Given a node with a metric store, when it is stopped by SIGTERM and started again, then the
      second start succeeds and no rrdcached of the first is left.
- [ ] Given a peer that stops reading, when the node keeps answering it, then the node's memory
      for that link stays under a stated bound and the link ends.
- [ ] Given a frame whose length exceeds the cap, when it arrives, then the link ends without
      allocating it; given the largest change stream answer, then it passes.
- [ ] Given a target that does not answer, when it is polled for an hour, then the node logs the
      busy slot at most once per state change, not every poll.
- [ ] Given `scripts/check-all.sh` at load average 9 or above, when the TCP adapter's stop test
      runs, then it passes, without weakening what it asserts.
- [ ] Given the four backlog entries, when the ticket closes, then each is deleted.

## Read first

- Touches: `crates/imedge-adapter-rrd/`, `crates/imedge-node/`, `crates/imedge-wire/`,
  `crates/imedge-adapter-php-hub/src/link.rs`, `crates/imedge-app/`,
  `crates/imedge-adapter-tcp/`, `docs/backlog/`
- The four backlog entries.

## Blocked by

- docs/plan/rust-migration/35-credentials-taken-row-by-row.md

## Mode

unattended; asked for by the maintainer on 2026-11-26.
