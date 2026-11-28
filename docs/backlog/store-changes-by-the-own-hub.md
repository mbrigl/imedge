# Over a link, only the node's own hub changes a metric store, by configuration, not by role

**Observed.** Over a peer link, `rrd.flush`, `rrd.forget`, `rrd.flushAndForget`, `rrd.delete`, and
`metricStore.scheduleForDeletion` change a metric store. In the transition mode every certificate
of the PHP hub's CA holds the peer role. By the maintainer's decision of 2026-11-24 the node
therefore accepts these methods over a link only from the peers of `[mesh.peers]`, its own hub.
Every other peer gets -32003. The local socket is unchanged. The check reads the direct peer of
the link: a call the hub relays for another node passes as the hub's
(`forwarded-call-checked-against-the-relay.md`). Step 2 gives these methods a role of their own,
checked at the call's origin, in place of the list of peers.

Two limits hold in step 1:

- `rrd.graph`, `rrd.data`, and `rrd.calculate` already have rrdcached flush the files their `DEF`s
  name, so `rrd.flush` on the hub-only list is mostly symbolic.
- The PHP hub relays the calls of other PHP nodes as its own, so the rule does not stop them. The
  role checks at the call's origin in step 2 close that.

**Where.** The class `Access::OwnHubs` of these methods in `STORE_METHODS` of
`crates/imedge-adapter-compat/src/metrics.rs`, and `serve_compat` in
`crates/imedge-node/src/peer_links.rs`, which reads it.
