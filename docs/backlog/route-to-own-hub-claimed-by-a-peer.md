# A peer may claim a route to the node's own hub

**Observed.** `mesh::routes_via` learns a route to every node a peer names in its answer to the
routing message, the node's own hub included. `Mesh::next_hop` prefers a direct link, but while
the link to the hub is down it sends the node's own calls to the hub, and the notifications other
peers pass on to it, to the peer that claimed the route. That peer could read or withhold them. The
PHP mesh routes the same way; this node could refuse routes to the peers it links to itself,
which `Mesh::reserve` already names. Found by the whole-branch security review of 2026-11-27
(lesser 8).

**Where.** `crates/imedge-adapter-php-hub/src/mesh.rs` (`routes_via`) and
`crates/imedge-adapter-php-hub/src/link.rs` (`Mesh::exchange_routes`, `Mesh::next_hop`).
