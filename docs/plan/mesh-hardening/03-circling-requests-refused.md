# Ticket: A node refuses a request it already passed on when it comes back

## What to build

Step 1 hardening of the peer links (spec: docs/plan/mesh-hardening/spec.md, story 4). The PHP
mesh's messages carry no hop count, so a request passed on along stale routes can circle over three
or more nodes until a link times out. Afterwards a node remembers for a short time the requests it
passed on, by the link they came from, their id, and their target, and answers one that arrives
again -32004, as for an unreachable target. Nothing changes on the wire. The memory is bounded by
entries and by age, each a named constant. Backlog: docs/backlog/routing-without-hop-limit.md,
which this ticket deletes.

## Acceptance criteria

- [ ] Given three in-process nodes A, B, C whose routes send a request for X from A to B, B to C,
  and C to A, when A passes on a request for X, then it comes back to A once and A answers it
  -32004 instead of passing it on again, and the caller receives that error.
- [ ] Given a request passed on and answered, when a new request with another id for the same
  target arrives, then it is passed on as today.
- [ ] Given the memory full or its entries older than their age, when requests keep arriving, then
  the oldest entries go first and the memory stays within its bound.
- [ ] A notification that comes back is dropped and not passed on again.
- [ ] The backlog entry is deleted; `schema/php-hub/mesh-protocol.md` names the node's behaviour
  where it says the PHP node enforces no hop limit.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/link.rs` (`Mesh::pass_on`),
  `crates/imedge-adapter-php-hub/tests/`, `schema/php-hub/mesh-protocol.md`,
  `docs/backlog/routing-without-hop-limit.md`
- The bounds conventions of `docs/CONVENTIONS.md` (every queue and memory has a named bound).
- The seam: the in-process link tests of passing on.

## Blocked by

- docs/plan/mesh-hardening/01-routes-to-own-links-refused.md

## Mode

unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): everything is tested in
process, nothing reaches a device or the PHP hub. Stop after three full runs of
`scripts/check-all.sh` that stay red for the same cause, or when a criterion would change the mesh
protocol on the wire; then leave the state here and hand off.
