# Three tests that check less print a notice the build check does not read

**Observed.** Ticket 06 of `docs/plan/backlog-defects-hygiene/` has the build check read every
notice that ends in "this test checks nothing". It fails the step where the tool the notice names
is installed, and reports the notice otherwise. Three tests print a notice of another kind: one
part of the test checks nothing, while the rest still checks. None ends in the phrase, so the
build check neither fails nor reports them:

- `crates/imedge-adapter-php-hub/tests/php_node.rs`: "the test's user is root or has a single
  group: the group set is not seen";
- `crates/imedge-node/tests/migrate_php.rs`: "the test's user has a single group: the owners it
  sets cannot be seen";
- `crates/imedge-adapter-snmp/tests/throughput.rs`: "IMEDGE_SNMP_BASELINE_RPS is not set; nothing
  to compare with". This one is no gap of the environment: the baseline is a variable a benchmark
  opts into.

The ticket left them; the reviews named them for the maintainer.

**Where.** `scripts/check-build.sh` (the reader of notices), the three tests above,
`OPS-cargo-tests-name-all-failures`.

**Next.** Decide whether a partial check is seen. If so, give it a phrase of its own, such as
"this test checks less", which the build check reports, and end the two group notices in it.
