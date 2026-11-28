# The change stream caps an answer by entries, not by bytes

**Observed.** `node.streamDbChanges` answers up to 10,000 entries, as the PHP node's
`XREAD COUNT 10000`, whatever their size. 10,000 entries of the widest row take 25 MB with
printable text at full size, and 138 MB where every character is one JSON escapes twice. So the
bounds of a peer link, `FRAME_AT_MOST` and `QUEUED_AT_MOST`, stay at 256 MiB, or a legitimate
answer would end its link at the same position forever. A frame near that bound costs several
times its size in memory: the read buffer, the payload's copy, the parsed `Value`, and a relayed
copy.

**Where.** `crates/imedge-adapter-php-hub/src/stream.rs` (`ENTRIES_AT_MOST`, `StreamMethods`),
`crates/imedge-adapter-php-hub/src/link.rs` (`FRAME_AT_MOST`, `QUEUED_AT_MOST`).

**Why it matters.** Capping an answer by bytes as well, ending it before the entry that would
pass a few megabytes, as the hub reads on from the last position anyway, would let the link
bounds drop to 64 MiB or less, and the memory a link can cost with them.
