# The test of a failed renewal saw the link end before the node's request

**Observed.** On 2026-12-10 the pre-push run of `scripts/check-all.sh --changed` on
`fix/ends-mysql-mode-needs-the-mark`, a change to `crates/imedge-hub` and its documents alone,
failed `a_failed_renewal_keeps_the_files_and_the_node_renews_again_later`
(`crates/imedge-node/tests/renewal.rs`) with "a renewal, not None" at `renewal`, line 198. `next`
returns `None` when the link has ended, not on a timeout: `within` panics on its 30 s. So the node,
or the TLS stream, closed one of the test hub's links before the node sent its `RenewCertificate`.
The log does not say on which of the test's links. The machine was loaded then: a design revision
and a review ran in two other sessions, each with `cargo`. Run alone right after, five times, the
test passed in 36 to 39 s each.

A flaky test is a defect ([`AGENTS.md` §5](../../AGENTS.md#5-quality-bar--definition-of-done)).
Not yet known: which link ended, and whether the node ends a link whose hello or welcome comes
late, or retries the renewal on a timer the test's order assumes.

**Where.** `crates/imedge-node/tests/renewal.rs` (`next`, `renewal`, the test at line 385), the
node's renewal over the hub link.
