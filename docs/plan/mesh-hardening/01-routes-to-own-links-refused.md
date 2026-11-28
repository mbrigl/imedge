# Ticket: A node refuses a route a peer claims to its own hub or to a node it links to itself

## What to build

Step 1 hardening of the peer links (spec: docs/plan/mesh-hardening/spec.md, story 1). While the
link to its own hub is down, a node today sends its calls for the hub, and the notifications other
peers pass on to it, to any peer that claimed a route to the hub. Afterwards the node refuses such
a route: a route a peer claims whose target is one of the node's own hubs or a node it links to
itself is not learned. Calls for such a node wait for the direct link, as for an unreachable
target. Backlog: docs/backlog/route-to-own-hub-claimed-by-a-peer.md, which this ticket deletes.

## Acceptance criteria

- [ ] Given a node whose own hub is H and a peer P that answers the routing message naming H, when
  the link to H is down and the node sends a call for H, then the call is not sent to P, and the
  caller gets the answer for an unreachable target.
- [ ] Given the same, when a peer passes on a notification for H, then the node drops it and does
  not send it to P.
- [ ] Given a peer P that names a node N of `[mesh.peers]` or of the node's connections, when the
  routes are exchanged, then no route to N via P is learned, and `node.getActiveRoutes` lists none.
- [ ] Given a peer P that names a node beyond that the node does not link to itself, when the
  routes are exchanged, then the route is learned as today.
- [ ] The backlog entry is deleted.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/mesh.rs`, `crates/imedge-adapter-php-hub/src/link.rs`,
  `crates/imedge-adapter-php-hub/tests/`, `docs/backlog/route-to-own-hub-claimed-by-a-peer.md`
- `schema/php-hub/mesh-protocol.md`, *Routing*.
- The seam: the in-process link tests of the routing in `crates/imedge-adapter-php-hub/tests/`.

## Blocked by

- None (can start immediately)

## Mode

unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): everything is tested in
process, nothing reaches a device or the PHP hub. Stop after three full runs of
`scripts/check-all.sh` that stay red for the same cause, or when a criterion would change the mesh
protocol on the wire; then leave the state here and hand off.
