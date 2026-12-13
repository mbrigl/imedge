# Ticket: Root gives files to the service user by one walk

## What to build

[SEC-root-gives-what-it-made](../../adr/SEC-root-gives-what-it-made.md) decides how a command run
as root gives files to the service user `imedge`. This ticket moves the code to that decision.
`crates/imedge-node/src/no_follow.rs` holds the walk that gives. The commands `enroll`, `csr`,
`certificate`, and `trust` with `--hub-link`, and `migrate-php` call it. Today the give is
spread over `enrollment.rs`, `certificates.rs`, `migrate_php.rs` (`service_user::hand_over`),
`no_follow.rs`, `service_user.rs`, and `main.rs`. The ADR's *Context* names the functions.

The ADR's clause 7 has the RRD adapter open the metric store through the descriptor the walk
opened, and write its inventory through it. The descriptor travels from `migrate_php.rs` through
a new function of `composition.rs`, beside `open_metric_stores`, to a second constructor
`RrdMetricStores::open_through`. `RrdMetricStores::open` and `open_metric_stores` stay as they
are, so the node's start and the hub's `crates/imedge-hub/src/icinga.rs` keep opening by path.
The dump reader of `imedge-adapter-php-hub` takes its private directory, of mode 0700, and the
file of its copy from the walk, through a new method `private_dir` of the port `NodeFiles`, and
gives nothing itself. Clause 7 of the ADR names what `Following` and a test's port do.

The maintainer accepted the ADR on 2026-12-13, by decision 13 of that day: it follows the
maintainer's decisions 8 to 12 and 15 to 23. The ADR stays `proposed` until the tests that cite
it exist (NUC-decisions-cite-tests §3). This ticket flips its status to `🟢 accepted` with
`Date: 2026-12-13`, in the ADR and in its index row, in the change that adds the citing tests.
The row stays under *Binding*.

The ADR's *Enforcement* lists the tests to write and the tests to re-cite, each by name. It also
names the review point: each give goes through the descriptor the walk opened.

The change closes two findings, and deletes the backlog entry of the first:

- `docs/backlog/enroll-second-pass-does-not-check-write-access-again.md`: the ADR's clause 6 has
  the command check write access on the descriptor it writes through, whatever an earlier pass
  found. The test swaps the directory between `Files::missing` and `Files::opened`, without a
  hook.
- The store part of the deleted entry `migration-opens-store-paths-as-root` (07b94b24): the
  adapter no longer opens the store or its inventory by path where the migration runs. The
  sockets of rrdcached and of the Redis server stay out of scope, as the ADR says; the backlog
  entry `migration-reaches-helper-sockets-by-path-as-root` records them, and this ticket leaves
  it.

The convention *Root decides on the descriptor it opened* of `docs/CONVENTIONS.md` states the
lesson that the ADR now decides. In the same change, the session replaces the entry by a link to
the ADR, or deletes it where the ADR's *Enforcement* names the same review point. The rule then
stands in one place.

## Acceptance criteria

- [ ] Given the ADR, when the move lands, then one module of `crates/imedge-node/src/` holds the
      give, and the commands call it as the ADR decides; the hand-off names each function that
      moved or went.
- [ ] Given the tests of the enrollment, of the hub link certificates, of the migration, and of
      the RRD adapter, when the move lands, then each passes unchanged, or the hand-off names the
      reason for each one that changed. The ADR changes six on purpose: the test of `csr`
      expects a key of root's to be refused, and so does the case of a pending key of
      `an_enrollment_as_root_gives_its_files_to_the_service_user`; the second case of
      `the_walk_gives_an_empty_directory_of_roots_put_in_place_between_the_passes` expects the
      directory's mode kept; the tests of `crates/imedge-adapter-php-hub/tests/php_node.rs`
      whose port names a user return a directory of their own making; `hand_over`'s tests move
      to the walk; and `a_directory_swapped_in_after_the_walk_made_one_keeps_its_mode` goes with
      the hook of `walk_making`.
- [ ] Given each test the ADR's *Enforcement* names, when it runs, then it cites the ADR with a
      `Verifies:` marker and passes.
- [ ] Given the citing tests, when the change lands, then the ADR and its index row read
      `🟢 accepted`, and `scripts/check-traceability.sh` passes.
- [ ] Given the moved code, when the review reads it, then each give, change of mode, and read
      for the service user goes through the descriptor the walk opened. This is a review point,
      not a test. A test of it has to swap an entry between the open and the give, and that
      needs a hook inside the path root runs, which the ADR forbids.
- [ ] Given `docs/backlog/`, when the move lands, then
      `enroll-second-pass-does-not-check-write-access-again.md` is gone.
- [ ] Given `docs/CONVENTIONS.md`, when the move lands, then *Root decides on the descriptor it
      opened* is a link to the ADR or gone, and no other document states the rule a second time.

## Read first

- Touches: `crates/imedge-node/src/enrollment.rs`, `certificates.rs`, `migrate_php.rs`,
  `no_follow.rs`, `service_user.rs`, `main.rs`, `composition.rs` (a function beside
  `open_metric_stores`), their tests under `crates/imedge-node/tests/` and
  `crates/imedge-hub/tests/enrollment.rs`,
  `crates/imedge-adapter-rrd/src/` (`lib.rs` with `RrdMetricStores::open_through`, `store.rs`,
  `inventory.rs`) and its tests under `crates/imedge-adapter-rrd/tests/`,
  `crates/imedge-adapter-php-hub/src/php_node.rs` (`NodeFiles`, `DumpReader`, `private_dir`) and
  `crates/imedge-adapter-php-hub/tests/php_node.rs`,
  `docs/adr/SEC-root-gives-what-it-made.md` and `docs/adr/README.md` (the status flip alone),
  `docs/backlog/enroll-second-pass-does-not-check-write-access-again.md`, `docs/CONVENTIONS.md`,
  and `docs/ARCHITECTURE.md` (the node's composition).
- [SEC-root-gives-what-it-made](../../adr/SEC-root-gives-what-it-made.md): in full.
- [SEC-tokens-name-node-until-switch](../../adr/SEC-tokens-name-node-until-switch.md),
  [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md), and
  [API-node-renews-over-hub-link](../../adr/API-node-renews-over-hub-link.md): header, *Decision*,
  *Enforcement*.
- `docs/CONVENTIONS.md`: *A rule changes everywhere it is stated*, *A test of a defence builds the
  attack*, *A hook for tests stays out of the public API*.

## Blocked by

- None (can start immediately)

## Mode

unattended, switched by the maintainer on 2026-12-13 (decision 14 of that day), once the ADR was
accepted:

- The tests the ADR's *Enforcement* names decide the criteria, but the review point.
- The scope is the give of the edge's commands run as root, the store opening of the RRD
  adapter, and the private directory of the dump reader; a wrong result costs one revert.
- It touches node keys and certificates, which run unattended under
  [OPS-claude-code-human-merges §8](../../adr/OPS-claude-code-human-merges.md). Its review checks
  it against the threats of the specification, the actor `imedge` among them
  ([OPS-claude-code-human-merges §9](../../adr/OPS-claude-code-human-merges.md)).
- A wrong give shows in the tests of the walk, of the enrollment, and of the migration, and in
  the review of each `fchown` and `fchmod`.
- The stop: where the ADR leaves a choice of the move open, the session hands off. It adds no
  hook for tests inside the path root runs.
