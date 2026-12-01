# Ticket: The hub keeps its central inventory in an SQLite database of its own

## What to build

An operator without a database server starts `imedge-hub`, and it opens one SQLite database file in
its state directory `/var/lib/imedge-hub`, with a schema this project owns
(DAT-central-store-own-schema). SQLite is the default store. The hub creates the database on the
first start through the project's migrations, opens it in WAL mode with one writing connection and a
pool of reading connections, and lets only its service account `imedge-hub` read it. The writing
connection runs with `synchronous=FULL`, so that a committed change survives a power loss
(DAT-central-store-own-schema §19). A second hub refuses to open a file a running hub holds.

A backup command of the hub writes a consistent copy while the hub runs. Only the hub process opens
the database file (DAT-central-store-own-schema §3, §8). So the command asks the running hub over
its admin socket, `/run/imedge-hub/admin.sock`, and the hub writes the copy with SQLite's online
backup or `VACUUM INTO`. This ticket serves the backup on that socket, and only root and
`imedge-hub` may open it. While no hub runs, the command may open the file itself and copy it.

The ADR on the hub's service account and local sockets, decision 6 of the spec's *ADR impact*,
decides the service account, the state directory, and the admin socket. The maintainer accepted it
in substance on 2026-11-30. If it is not yet in `docs/adr/`, the session proposes it with
`propose-adr` before any code. The maintainer reviews it before code is built on it
(NUC-decisions-are-proposed-then-accepted §4). Once it is in the tree, the session builds on it.

The schema keeps every entity and every tenant column of the `inventory-feature` schema at the
analysed commit (DAT-central-store-own-schema §7), in the words of the domain. This ticket adds
the inventory repository port to the application crate with what the store needs to open, migrate,
and back up; `docs/plan/hub/03-hub-link-registers-an-edge-node.md` adds the registration and
`docs/plan/hub/04-change-streams-over-the-hub-link.md` the ingest. No credential is written yet;
the first write and its encryption are `docs/plan/hub/07-rest-writes-targets-and-credentials.md`.

SQLite enters the build with `sqlx` and its bundled source (OPS-crates-chosen-per-port §3). The
build gates are narrower than SEC-no-system-libraries allows today, and this ticket lifts them.
This was the backlog entry *The build gates refuse libsqlite3-sys, which SEC-no-system-libraries
allows*, taken into this ticket by the maintainer on 2026-11-30:

- SEC-no-system-libraries §2 lets `ring` and `libsqlite3-sys` compile C code, and
  SEC-no-system-libraries §3 has `libsqlite3-sys` compile the SQLite source it bundles.
- `deny.toml` bans `libsqlite3-sys` (`[bans]`), and the step `only_ring_compiles_c` of
  `scripts/check-build.sh` lets only `ring` depend on `cc`. `docs/ARCHITECTURE.md` (*Build script*)
  describes both as refusing it until the hub needs SQLite. No crate of step 1 needs SQLite, and a
  gate for the bundled source that no crate exercises would go untested; so the narrowing stayed.
- The change removes the ban, lets `libsqlite3-sys` depend on `cc`, and fails the build when
  `libsqlite3-sys` is built without its feature `bundled`, with a self-test case for each in
  `scripts/test-check-build.sh`. It also fails the build when a feature that loads SQLite
  extensions is enabled (DAT-central-store-own-schema §15).
- Found by the whole-branch review of the documents of 2026-11-27 (should-fix 1).

The comments that name this ticket in `deny.toml` and `scripts/check-build.sh`, and the
sentence in `docs/ARCHITECTURE.md`, go with the narrowing.

## Acceptance criteria

- [ ] Given the tests of this ticket that cite DAT-central-store-own-schema with `Verifies:`, when
      the change lands, then that ADR's status line reads accepted, as the maintainer accepted it
      on 2026-11-30, and `scripts/check-traceability.sh` passes.
- [ ] Given the tests of this ticket that cite the ADR on the hub's service account and local
      sockets with `Verifies:`, when the change lands, then that ADR's status line reads accepted,
      as the maintainer accepted the decision on 2026-11-30, and `scripts/check-traceability.sh`
      passes.
- [ ] Given an empty state directory, when `imedge-hub` starts without a store setting, then it
      creates the SQLite database through the project's migrations, in WAL mode, and reports
      ready.
- [ ] Given an open database, when the writing connection's pragma `synchronous` is read, then it
      reports FULL.
- [ ] Given the schema description of `inventory-feature`, when a test lists its entities and
      tenant columns, then the SQLite schema holds each of them.
- [ ] Given a running hub, when a second hub starts on the same database file, then the second one
      refuses to start and names the file.
- [ ] Given a hub that writes, when the backup command runs, then it reaches the hub over
      `/run/imedge-hub/admin.sock`, opens no database file itself, and the copy the hub writes
      opens and holds a consistent inventory.
- [ ] Given a stopped hub, when the backup command runs, then it copies the file itself, and the
      copy opens.
- [ ] Given the database file and its backup, when their permissions are read, then only
      `imedge-hub` may read them.
- [ ] Given a running hub, when the admin socket's owner and mode are read, then only root and
      `imedge-hub` may open it.
- [ ] Given SQLite in the build, when the build script runs, then `cargo tree -i cc` lists only
      `ring` and `libsqlite3-sys`, a build without the bundled source fails, a build with a
      feature that loads extensions fails, and the release binaries stay static.
- [ ] Given the change, when the tree outside `docs/plan/` is searched for the path of this
      ticket, then none is found, since the narrowing it named is gone.

## Read first

- Touches: the SQLite adapter's crate (new), `crates/imedge-hub/`, `crates/imedge-app/`,
  `Cargo.toml`, `deny.toml`, `scripts/check-build.sh`, `scripts/test-check-build.sh`,
  `docs/ARCHITECTURE.md` (*Build script*), `docs/GLOSSARY.md`
- The ADR on the hub's service account and local sockets (decision 6 of the spec), its clauses on
  the service account, the state directory, and the admin socket.
- DAT-central-store-own-schema (clauses 1 to 8, 13 to 16, and 19, and its *Enforcement*),
  SEC-no-system-libraries §2 and §3, OPS-crates-chosen-per-port §3, ARC-hexagonal-ports-adapters.
- `schema/php-hub/central-schema.md`, for the entities and tenant columns the schema keeps.
- Glossary: **Hub node**, **Central schema**, **Tenant**.
- Prior art: the unreviewed branch `wip/rust-migration-14`, its schema and its tests, for facts
  only, not its crate layout.
- The golden path: the state store adapter `crates/imedge-adapter-store/`, an embedded store
  behind a port, and the program of `docs/plan/hub/01-hub-program-and-roles.md`.
- The seam: the SQLite adapter against a database file; the program as a process for the lock;
  the build script's self-test.

## Blocked by

- docs/plan/hub/01-hub-program-and-roles.md

## Mode

with the human until the maintainer has reviewed the ADR of decision 6 of the spec's *ADR impact*:
if it is not yet in the tree, the session starts by proposing it, and no code is written before that
review. Once it is reviewed, the ticket runs unattended under
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, the build script's self-test among them.
- The scope is a new adapter, its wiring in the hub, and the build gates; a wrong result costs one
  revert of the ticket's commits on the `feat/` branch.
- It changes the build gates as SEC-no-system-libraries allows, and the review checks that no
  other crate compiles C. Its ADR is the maintainer's to accept; the session only proposes it
  (clause 12). The status flip of
  DAT-central-store-own-schema carries the maintainer's recorded acceptance of 2026-11-30, and the
  human's merge of the `feat/` branch lands it.
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the hub's
  composition crate and `docs/ARCHITECTURE.md` with every ticket of this plan.
- A wrong result shows as a gate that passes a system SQLite or an extension loader in its
  self-test, or a second hub that opens the file. The self-test and the process test prove it
  right.
- Stop when `sqlx` with bundled SQLite does not build statically for both targets, or when
  `scripts/check-all.sh` stays red three times for the same cause; then leave the state here and
  hand off.
