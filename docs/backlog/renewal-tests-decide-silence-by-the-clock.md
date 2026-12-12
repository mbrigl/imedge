# Three renewal tests decide that the node sends nothing by a wait on the clock

**Observed.** Ticket 01 of `docs/plan/backlog-defects-hygiene/` made the test of a failed renewal
order by events, not by the clock. Three other tests of `crates/imedge-node/tests/renewal.rs`
still decide that the node sends no request by waiting a fixed time on the hub link
(`tokio::time::timeout` on the next frame) and taking the timeout as the answer:

- `a_node_whose_certificate_expired_renews_nothing_and_must_enroll_again`: 3 s;
- `a_node_whose_hub_does_not_renew_warns_once_per_link`: 2 s;
- `a_refusal_for_good_ends_the_renewal_and_the_node_must_enroll_again`: 2 s.

Each wait costs its seconds on every run. Under load, a request the node sends late passes
unseen, so a defect can pass the test. The hand-off of ticket 01 counted four such tests; the file
holds these three.

**Where.** `crates/imedge-node/tests/renewal.rs`, `crates/imedge-node/src/renewal.rs`,
`API-node-renews-over-hub-link`.

**Next.** Have each test wait for an event the node logs after it decided not to renew, such as
the line it already logs, and then for a frame the node sends anyway, so that no fixed wait
decides the absence.
