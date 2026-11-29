# Conventions — IMEdge Node (Rust)

> How this project writes code and tests **where no check decides it**: the judgement calls. What
> a module may know, what a test asserts and never does, the shape of an error, how a thing is
> named when the glossary has no word for it. Whoever settles a convention updates this file
> inline, an agent included, in the same change as the review or code that settled it. The
> reviewer always has it ([NUC-documents-are-fixed §6](adr/NUC-documents-are-fixed.md)).

An entry says in a sentence or two what is done and why; the why tells a convention from a habit.
A convention a check can decide is the check, not an entry. One that constrains future choices is
an ADR. What the golden path already shows needs none. Few entries that hold beat many that are
skimmed. The design revision drops what prevented nothing
([`AGENTS.md` §5](../AGENTS.md#5-quality-bar--definition-of-done)).

- **A rule changes everywhere it is stated** — a change to a rule, a step, or a name searches
  the tree for its old wording and for every citation of its anchor, and corrects them in the
  same change. A link check sees the anchor, never a sentence that restates it.
- **A self-test asserts what it builds** — it takes its fixtures from the tree it copies or writes
  them itself, never from the template's own ADRs, scripts, or numbers, so it holds in a derived
  project and after a normalization.
- **A check's cases are a table** — a new or changed check writes its cases into a table under
  `scripts/fixtures/` before its code, and its self-test reads the table, so a port of the
  checks is held to the same cases. A case expects a key, a rule identifier and a reason word that
  the message ends in, such as `[docs/adr-index:twice]`, and the data of the finding, never its
  wording, so that rewording a message breaks no port.
- **PHP-hub work in commits of its own** — a change to `crates/imedge-adapter-php-hub/` or its
  test data stands in commits apart from generic changes, with the scope `adapter-php-hub`, so
  that the history shows what serves only the PHP hub and step 2 can replace it
  ([ARC-php-hub-rows-in-adapter](adr/ARC-php-hub-rows-in-adapter.md)). A ticket that needs both
  commits the generic part first. Decided by the maintainer on 2026-11-21.
- **Pure utility crates** — `serde`, `sha1`, `thiserror`, `toml`, `uuid`: the only crates the
  domain crate and the application crate depend on besides each other. They compute and perform
  no I/O, so domain tests stay exact and fast. `toml` joined to read the scenario definitions the
  domain crate embeds; `sha1` joined for the UUIDv5 the scheduler spreads targets by, since the
  feature `v5` of `uuid` brings `sha1_smol`, whose licence `deny.toml` does not allow. The
  structural test `crates/imedge-node/tests/architecture.rs` reads the crates named before the
  colon of this entry, so a crate joins by its name there
  ([ARC-hexagonal-ports-adapters](adr/ARC-hexagonal-ports-adapters.md), *Latitude*).
- **A test that depends on the role checks what the build carries** — *paused since 2026-11-27,
  with the test run of the `hub` feature alone: no adapter sits behind that feature yet, so the
  run only tested the default build minus the edge
  (`docs/backlog/hub-alone-test-run-paused.md` brings both back).* A test of the composition root
  asks `composition::built_roles()` instead of assuming the default `all-in-one`, since the build
  script also runs the tests with the `edge` feature alone.
- **What rests on upstream code names its source** — an item that rests on reading a repository
  of im-edge names it once per repository, with the analysed commit of `docs/reference/README.md`:
  `Mirrors im-edge/<repo>@<commit>: <what>` for a format, protocol, or schema rebuilt in own words,
  `Derived from im-edge/<repo>@<commit>: <what>` for content translated from upstream files. A data
  file names it in a `NOTICE.md` beside it, and analysis under `docs/reference/` names none.
  `node`, `snmp-feature`, `metrics-feature`, `inventory-feature`, and `tcp-feature` are
  MIT-licensed (the maintainer, 2026-11-29), so what rests on them keeps their copyright notice and
  licence text through [`THIRD-PARTY-NOTICES.md`](../THIRD-PARTY-NOTICES.md), to which each such
  `NOTICE.md` points. Nothing may rest on a repository whose licence `docs/reference/README.md`
  does not record.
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
  checked or saturating, or carries an `#[allow]` whose reason says why it cannot overflow.
- **Absence is no answer** — a timeout or a failed report counts as no answer, and a cut walk
  or a failed SNMP context as a partial one; neither counts as an empty answer. A partial answer
  is no whole answer: a target's answer is whole only where every part of it is (`Answer` of
  `imedge-app`), so that nothing is deleted or decided on what a device did not say. Tickets 26,
  31, and 37 each had a review send back such a case.
- **A test orders by events, not by the clock** — a test waits for the event it asserts on, such
  as a message, a state, or a barrier, and never for a sleep or a time that passed, so that it
  holds under load. The tests of tickets 08, 09, 31, and 36 failed under load or were sent back
  for waiting on a clock.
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
  whose cost the tests never wrote.
- **A hook for tests stays out of the public API** — a hook that only tests call stands behind a
  feature `testing` of its crate or in a test-support module, never in the public API, so that
  production code cannot call it. A build without the feature offers no hook, as `TestCa` of
  `imedge-adapter-pki` shows. A store review of 2026-11-27 found `RedbStateStore::keeping` and
  `MetricQueue::measurements` public, and ticket 11 of the design revision of 2026-11-28 moved them.
