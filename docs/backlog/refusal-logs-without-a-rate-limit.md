# A refusal for the allowed networks is logged without a rate limit

**Observed.** Each call the node refuses because it would send a stored credential outside
`[snmp] allowed-networks` writes one `<4>` line to the journal, with its method and link, as
ticket 05 of the mesh-hardening plan asks. The refusal costs microseconds, so a peer of the hub,
or a client of the local socket, that calls `snmp.walk` of an outside address in a loop writes
thousands of lines a second. journald's rate limit per unit, by default 10,000 messages in 30 s,
then drops the node's other messages with them, such as the stats line and the events.

Options: tell each refusal once per method, link, and address within a window, and count the
rest in a line per window; or keep a token bucket per link and say how many lines it dropped;
or leave the line to the caller's own node once step 2 authorises calls at their origin.

**Where.** `CompatRpc::answer_over` and `refusal` in `crates/imedge-adapter-compat/src/lib.rs`,
which the local socket and the peer links (`crates/imedge-node/src/peer_links.rs`) call.
