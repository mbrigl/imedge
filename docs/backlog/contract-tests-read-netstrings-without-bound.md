# The contract tests read a netstring without a bound

**Observed.** The wire crate offers only bounded reads since branch fix A, but the contract-test
harness keeps its own `unframe`, which buffers a frame of any length its digits name. It reads
only from the node under test, so it is no hole in the node; a node that sends a wrong length
makes the harness buffer without end instead of failing the case. A bound in the harness, or
`imedge_wire::netstring::unframe_at_most` at the cost of a dependency, would fail the case
instead. Found by branch fix A of 2026-11-27 (its doubts).

**Where.** `crates/imedge-contract-tests/src/wire.rs` (`unframe`).
