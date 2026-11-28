# The change stream is trimmed only when records are written

**Observed.** The state store trims its change stream to `keep` entries in `write`, the path of
`apply`. The paths that only delete, `forget_target` and `delete_unconfirmed`, append entries and
never trim, so the stream grows past `keep` until the next `apply`. This is harmless: every node
that polls applies updates soon. Found by the whole-branch store review of 2026-11-27 (lesser 7).

**Where.** `crates/imedge-adapter-store/src/lib.rs` (`delete`, `write`, `trim`).
