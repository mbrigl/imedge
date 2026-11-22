# A request passed on along routes has no hop limit

**Observed.** The PHP mesh's messages carry no hop count, and the PHP node declares a limit of 30
hops but enforces none (`schema/php-hub/mesh-protocol.md`). A node passes a request on along its
routes and never back over the link it came from, but a loop over three or more nodes with stale
routes would pass a request round until a link times out. The routes reach one hop beyond a peer,
which keeps such loops unlikely in step 1. A hop limit needs a field the PHP nodes would carry
on unchanged, or the protocol of step 2.

**Where.** `crates/imedge-adapter-php-hub/src/link.rs` (`Mesh::pass_on`).
