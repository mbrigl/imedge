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
- **A test that depends on the role checks what the build carries** — a test of the composition
  root asks `composition::built_roles()` instead of assuming the default `all-in-one`, since the
  build script also runs the tests with the `edge` and the `hub` feature alone.
- **What rests on unlicensed upstream code carries a marker** — an item that rests on reading
  `node`, `snmp-feature`, `metrics-feature`, or `inventory-feature` carries
  `LICENSE-PENDING(im-edge/<repo>@<commit>): <kind> — <what>` once per repository, with the
  analysed commit of `docs/reference/README.md`, so that `git grep LICENSE-PENDING` lists what the
  licence must cover. The kind is `interface` for a format, protocol, or schema rebuilt in own
  words, `derived` for content translated from upstream files; a data file carries the marker in a
  `LICENSE-PENDING.md` beside it, analysis under `docs/reference/` carries none, and a marker goes
  once `docs/reference/README.md` records the repository's licence.
- **Third-party data keeps its licence beside it** — a file copied under another licence that
  permits it, such as Datadog's BSD-licensed walks, stands in its own directory beside that
  licence's text and a notice of its origin, commit, and changes, while a GPL-licensed walk, such
  as one of LibreNMS, never enters the repository (the maintainer, 2026-11-22).
- **The import refuses what it cannot carry** — the import of a PHP node's configuration fails on a
  field it has no place for instead of dropping it, so an operator never loses a setting silently.
