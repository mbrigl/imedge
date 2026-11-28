# The handshakes of one IPv6 host are bounded per address, not per prefix

**Observed.** A listener runs at most `HANDSHAKES_PER_ADDRESS_AT_MOST` (8) TLS handshakes per
source address, keyed by the whole address. A host on IPv6 usually holds a /64 and can send from
eight of its addresses, so one host fills all `HANDSHAKES_AT_MOST` (64) and keeps other peers'
links out until its handshakes time out. Keying an IPv6 address by its /64 would close that.
Found by branch fix A of 2026-11-27 (its doubts).

**Where.** `crates/imedge-adapter-php-hub/src/link.rs` (`Handshake::start`, the map
`by_address`).
