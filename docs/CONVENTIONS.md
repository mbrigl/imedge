# Conventions — IMEdge Node (Rust)

> How this project writes code and tests **where no check decides it**: the judgement calls. What
> a module may know, what a test asserts and never does, the shape of an error, how a thing is
> named when the glossary has no word for it. What an entry holds, who adds it when, and where a
> convention belongs instead is [NUC-documents-are-fixed §6](adr/NUC-documents-are-fixed.md).

The why of an entry tells a convention from a habit. What the golden path already shows needs
none. Few entries that hold beat many that are skimmed; which go is
[`AGENTS.md` §5](../AGENTS.md#5-quality-bar--definition-of-done).

- **A rule changes everywhere it is stated** — a change to a rule, a step, or a name searches
  the tree for its old wording and for every citation of its anchor, and corrects them in the
  same change. A link check sees the anchor, never a sentence that restates it.
- **A self-test asserts what it builds** — it takes its fixtures from the tree it copies or writes
  them itself, never from the template's own ADRs, scripts, or numbers, so it holds in a derived
  project and after a normalization.
- **A check's cases are a table** — a new or changed check writes its cases into its table
  before its code. A case expects a key, a rule identifier and a reason word that the message ends
  in, such as `[docs/adr-index:twice]`, and the data of the finding, never its wording, so that
  rewording a message breaks no port. The reader of a table refuses every line, field, and word it
  does not read, so that a typo stops the self-test instead of dropping a case unseen. Two reviews
  of ticket 02 of the revision of 2026-11-18 found such cases, and four readers of the project
  skipped a line they did not read until NUC v0.12.1. That a check has a table and its self-test
  reads it is the rule `docs/check-tables`.
- **Pure utility crates** — `serde`, `sha1`, `thiserror`, `toml`, `uuid`: the only crates the
  domain crate and the application crate depend on besides each other. They compute and perform
  no I/O, so domain tests stay exact and fast. `toml` joined to read the scenario definitions the
  domain crate embeds; `sha1` joined for the UUIDv5 the scheduler spreads targets by, since the
  feature `v5` of `uuid` brings `sha1_smol`, whose licence `deny.toml` does not allow. The
  structural test `crates/imedge-node/tests/architecture.rs` reads the crates named before the
  colon of this entry, so a crate joins by its name there
  ([ARC-roles-and-protocol-crates](adr/ARC-roles-and-protocol-crates.md), *Latitude*).
- **What rests on upstream code names its source** — an item that rests on reading a repository
  of im-edge names it once per repository, with the analysed commit of `docs/reference/README.md`:
  `Mirrors im-edge/<repo>@<commit>: <what>` for a format, protocol, or schema rebuilt in own words,
  `Derived from im-edge/<repo>@<commit>: <what>` for content translated from upstream files. A data
  file names it in a `NOTICE.md` beside it, and analysis under `docs/reference/` names none.
  `node`, `snmp-feature`, `metrics-feature`, `inventory-feature`, and `tcp-feature` are
  MIT-licensed (the maintainer, 2026-11-29), so what rests on them keeps their copyright notice and
  licence text through [`THIRD-PARTY-NOTICES.md`](../THIRD-PARTY-NOTICES.md), to which each such
  `NOTICE.md` points. Nothing may rest on a repository whose licence `docs/reference/README.md`
  does not record. A claim of how the PHP hub or node behaves, on which a test, a
  comparison, or a runbook rests, cites the file and line at the analysed commit it was read
  from. Reviews of tickets 20, 21, 22, and 24 of the hub found such a claim false.
- **Third-party data keeps its licence beside it** — a file copied under another licence that
  permits it, such as Datadog's BSD-licensed walks, stands in its own directory beside that
  licence's text and a notice of its origin, commit, and changes, while a GPL-licensed walk, such
  as one of LibreNMS, never enters the repository (the maintainer, 2026-11-22).
- **The import refuses what it cannot carry** — the import of a PHP node's configuration fails on a
  field it has no place for instead of dropping it, so an operator never loses a setting silently.
- **Every input from outside names its bound** — a queue, a frame, a page, a wait, or a list that
  a peer, a device, a client, or a file fills has a named limit, and a test passes it, so that no
  caller makes the node buffer or wait without end. Ten tickets of step 1 had a missing bound
  sent back by their review (06, 08, 09, 11, 12, 13, 24, 30, 34, 36). Clippy refuses the
  unbounded queues and reads that `clippy.toml` names outside a test; a use bounded by other
  means carries an `#[allow]` whose reason names the bound. A module whose sum or count decides
  such a bound denies clippy's `arithmetic_side_effects` outside a test, so its arithmetic is
  checked or saturating, or carries an `#[allow]` whose reason says why it cannot overflow. The
  bound covers cost too: the work per input grows at most linearly with it, and a test at the
  bound measures that. A bound on what a link sends holds against the link's timeouts at the
  slowest peer it serves. Reviews of the hub plan sent back a quadratic cost three times (tickets
  10 and 20) and a bound that broke a link's timer four times (ticket 09).
- **A tenant's rows are filtered inside the store** — a read or a write bound to a tenant is
  filtered and checked inside the store's read or transaction, never after it. Reviews of tickets
  13 and 24 of the hub found lists that read the rows of every tenant and filtered or paged them
  afterwards.
- **A tenant test holds the default tenant and a gone owner** — a test of a read or a write bound
  to a tenant holds a row of another tenant, a row of the default tenant (none), and a row whose
  owner was deleted meanwhile. Reviews of tickets 04, 06, 07, 08, 10, 13, 15, and 17 of the hub
  each found a tenant case missed, mostly at those edges.
- **A command of several steps says what each failure leaves** — a command or an exchange whose
  steps have side effects, such as a switch, a migration, or a renewal, lists each step's failure
  and what the operator or the peer does next, before its code. A refusal after a side effect
  undoes it or names it. Reviews found these one round at a time in tickets 22 and 27 of the hub,
  and ticket 02 left a lock file that only root owned.
- **A fake keeps the rules the criterion rests on** — a fake peer or store in a test of a
  criterion enforces the rules of the real one that the criterion rests on, and a fixture holds
  the real case. In the hub plan the fake hub of ticket 27 renewed any certificate, and the fake
  store and static RRD files of ticket 21 never reached the real path.
- **A move pins what the old code does at the boundary** — before a dependency or an implementation
  is replaced, the work reads the old code where it meets the network, the operator, or the caller.
  It lists under *What must stay* of the spec's *Existing behaviour* what that code does there, such
  as the source address of an answer, a socket option, a line it reports, or a count it keeps. A
  test pins each item before the move, since the old suite holds only what someone once asked for.
  In ticket 02 of the spec `async-snmp-from-its-release`, the trap receiver lost three such items
  that no test held: the answer from the address an inform reached (4d45c4c6), a unicast source for
  the answer to a broadcast (afff93af), and the line on a failed authentication (b00790eb). Two
  rounds of review found them.
- **A synthetic fixture hangs its case on names of its own** — a test that builds a synthetic
  dependency graph, tree, or set of crates puts the case it asserts on below a crate or a path
  that only the fixture names, never below a real one. The workspace grows, and a real name
  that one crate holds today is shared by two tomorrow. Ticket 01 of the spec `protocol-crates`
  hung `icinga-api` below `socket2` and expected only `proto-tcp` to reach it; ticket 02 added
  `proto-icmp` on `socket2`, the check rightly named both, and the fixture had to change.
- **Absence is no answer** — a timeout or a failed report counts as no answer, and a cut walk
  or a failed SNMP context as a partial one; neither counts as an empty answer. A partial answer
  is no whole answer: a target's answer is whole only where every part of it is (`Answer` of
  `imedge-app`), so that nothing is deleted or decided on what a device did not say. Tickets 26,
  31, and 37 each had a review send back such a case.
- **A test orders by events, not by the clock** — a test waits for the event it asserts on, such
  as a message, a state, or a barrier, and never for a sleep or a time that passed, so that it
  holds under load. It asserts no upper bound on how long a step took: what the step says or
  leaves decides it. The one bound a test may assert is a guard against a hang, such as
  `common::within` of the hub's tests or the retry of `Hub::inventory`, set far beyond the time
  the step needs. The tests of tickets 08, 09, 31, and 36 failed under load or were sent back
  for waiting on a clock. In December 2026 a hub test that took one reply as the last event, and a
  self-test that asserted a run ended within two seconds, each failed in CI under load. A trap test
  of the SNMP adapter that slept for the attempts of a failing build and sent one inform into a
  fixed window failed `nuc gate` on the branch of pull request #77 under load. A stress
  run proves a fix of a flaky test only where it fails on the unfixed tree. Where load alone does
  not make it fail, a stall or a collision injected at the suspected step is the evidence. In
  tickets 01 and 02 of backlog-defects-hygiene, twenty runs beside busy loops passed on the unfixed
  tree, and only an injected stall and an injected socket on the port showed the cause.
- **A test process forks while it holds nothing a child keeps** — a child that another thread of the
  test process forks holds a copy of every descriptor until it runs its program. So a test starts
  its processes through a guard its crate's tests share, where the crate has one, as
  `crates/imedge-hub/tests/common/mod.rs` holds it while the central inventory is open and
  `crates/imedge-node/tests/common/mod.rs` while a state store is open. A crate without one holds no
  lock or file a child would keep across a fork. No test runs a file it wrote in its own process.
  `crates/imedge-hub/tests/forks.rs` fails on a process that a test of the hub or of the edge node
  starts outside its guard. The build job failed once with ETXTBSY on a script a test wrote and ran
  (4ba2334f), and once on "another hub holds the database" from a child that kept the inventory's
  lock (018c717f).
- **A figure is measured** — a size, a cost, or a time that a comment, a document, or a commit
  message claims for the code is measured on that code, and the hand-off names the measurement, so
  that no reader trusts an estimate as a bound. A named bound, such as 64 MiB a frame, is a decision
  and no claim; what it admits, such as the largest message, is a claim. Tickets 04 and 05 of
  mesh-hardening each had a review send back a figure nobody had measured: the largest message of a
  link, the milliseconds of a look-ahead, and the cores a sweep keeps busy.
- **A test of a defence builds the attack** — a test of a bound or a refusal against a peer, a
  caller, or a file builds the case an attacker would choose, in the attacker's position, such as
  the caller on the loop, besides the case the criterion names. The test of ticket 03 of
  mesh-hardening put the caller off the loop it tested, and three reviews of ticket 05 found seeds
  whose cost the tests never wrote. Ticket 06 of takeover-hardening tested that a peer link stays
  up through the local socket, not through a peer link, and its review named it.
- **A hook for tests stays out of the public API** — a hook that only tests call stands behind a
  feature `testing` of its crate or in a test-support module, never in the public API, so that
  production code cannot call it. A build without the feature offers no hook, as `TestCa` of
  `imedge-adapter-pki` shows. A store review of 2026-11-27 found `RedbStateStore::keeping` and
  `MetricQueue::measurements` public, and ticket 11 of the design revision of 2026-11-28 moved them.
  Ticket 08 of takeover-hardening made `Mesh::with_answers_share` public, past the stop of its own
  ticket, and the review of the whole branch sent it back. No check can decide it, since a public
  function may serve a trait, a macro, or another crate. The reviewer reads the list of
  [`scripts/sensor-test-hooks.sh`](../scripts/sensor-test-hooks.sh): each `pub fn` under
  `crates/*/src/` that no production path names. The sensor reads the whole tree, so the reviewer
  runs it at the base and at the head of the change and judges each function the head adds.
