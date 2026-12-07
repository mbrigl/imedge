# The health report of an edge node does not show the fill of its state store

**Observed.** API-hub-link-drops-deleted-nodes §13 has the runbook of the hub's switch bound the
time between the switch and the acceptance: 7 days by default, shorter for a node whose state store
would reach its limit sooner, "at the fill its health report shows". Ticket 22 of the hub wrote that
runbook. The health report of an edge node names its program version, the buffer `measurements` of
the metric queue, and its metric stores. No figure shows how many entries the change stream keeps or
how far it is from the store's limit, `MAX_ENTRIES` (500,000 entries). `imedge rpc --command
node.getHubSettings` shows the positions alone. The README's runbook therefore has the operator
estimate the entries a node writes per day from its log and its targets, which a report should state
instead.

**Where.** `crates/imedge-node/src/composition.rs` (the buffers of the answers of the hub link),
`crates/imedge-adapter-store/src/lib.rs` (`MAX_ENTRIES`), README, *Switching the hub*.

**Next.** Report the stream's kept entries and its limit as a buffer of the health report, such
as `change stream`, and have the runbook read the bound from it.
