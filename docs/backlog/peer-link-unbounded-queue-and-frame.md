# A peer link buffers without bound: its queue to the peer and its frames

**Observed.** Each peer link queues what it sends in an unbounded channel, so a peer that stops
reading lets the node's memory grow with every call and answer for it. The netstring reader takes
a length of up to nine digits, as the PHP reader does, so one frame may claim about 1 GB of
buffer. The change stream answers of up to 10,000 entries need large frames. A bound on the
queue and a cap on the frame length, both above what the change stream needs, would end a link
that exceeds them.

**Where.** `crates/imedge-adapter-php-hub/src/link.rs` (`Mesh::join`),
`crates/imedge-wire/src/netstring.rs`, `crates/imedge-wire/src/codec.rs`.
