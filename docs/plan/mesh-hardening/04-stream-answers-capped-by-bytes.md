# Ticket: An answer of the change stream ends by its size, and a link admits 64 MiB

## What to build

Step 1 hardening of the peer links (spec: docs/plan/mesh-hardening/spec.md, story 6; open
decision 9 of the step 1 pull request, decided 2026-11-28). `node.streamDbChanges` answers up to
10,000 entries whatever their size, up to 138 MB, so a link admits frames and queues of 256 MiB.
Afterwards an answer also ends before the entry that would take it past a byte bound of about
16 MiB, with at least one entry; the hub reads on from the last position it holds. Then the frame
bound and each queued budget of a link drop to 64 MiB. Backlog:
docs/backlog/stream-answer-capped-by-entries-not-bytes.md, which this ticket deletes.

## Acceptance criteria

- [ ] Given 10,000 entries of the widest row with every character one that JSON escapes twice, when
  the hub calls `node.streamDbChanges`, then the answer stays within the byte bound, ends at an
  entry boundary, and the next call from its last position returns the rest, with no entry lost or
  repeated.
- [ ] Given one entry larger than the byte bound, when it is read, then it goes out alone and the
  stream advances past it.
- [ ] Given ordinary entries, when the golden stream tests run, then they pass unchanged.
- [ ] Given the worst legitimate answer under the new cap, when it crosses a link, then it fits the
  64 MiB frame bound with room, and a frame above 64 MiB ends the link as today's above 256 MiB.
- [ ] `FRAME_AT_MOST`, `QUEUED_AT_MOST` and the answers' budget are 64 MiB; ARCHITECTURE and
  the backlog entry `passed-back-answers-test-peaks-at-1-gb` are updated where they name 256 MiB.
- [ ] The backlog entry is deleted.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/stream.rs` (`ENTRIES_AT_MOST`, `StreamMethods`),
  `crates/imedge-adapter-php-hub/src/link.rs` (`FRAME_AT_MOST`, `QUEUED_AT_MOST`),
  `crates/imedge-wire/`, `docs/ARCHITECTURE.md`,
  `docs/backlog/stream-answer-capped-by-entries-not-bytes.md`
- `schema/php-hub/mesh-protocol.md`, *The change stream answer*.
- The seam: the stream method's tests and the golden stream tests; the link's frame tests.

## Blocked by

- docs/plan/mesh-hardening/03-circling-requests-refused.md

## Mode

unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): everything is tested in
process, nothing reaches a device or the PHP hub. Stop after three full runs of
`scripts/check-all.sh` that stay red for the same cause, or when a criterion would change the mesh
protocol on the wire; then leave the state here and hand off.
