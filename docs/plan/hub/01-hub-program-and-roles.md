# Ticket: The hub program exists, and the roles split by program

## What to build

An operator installs `imedge-hub` as a program of its own. It reads a configuration of the role
hub, tells systemd it is ready, and stops cleanly; it holds no store and no link yet, which
`docs/plan/hub/02-hub-store-in-sqlite.md` and `docs/plan/hub/03-hub-link-registers-an-edge-node.md`
add ([spec](spec.md)).

The hub is a composition crate of its own (ARC-roles-by-composition §5). It replaces the Cargo
feature `hub` of the edge's composition crate (ARC-roles-by-composition §6). An all-in-one host
runs both programs as two services (ARC-roles-by-composition §3), so the Cargo features `hub` and
`all-in-one` of `imedge-node` go. The feature `edge` may stay; the default features become those
of an edge node with the support of the PHP hub. The session decides the name of the hub's crate
and what of the node's shared code moves into a shared crate, within that ADR's latitude.

The edge's program `imedge` refuses a configuration of the role hub with a message that names
`imedge-hub`, and one of the role all-in-one with a message that names both programs.

`imedge migrate-php` changes with it. Today `derive_role` in `crates/imedge-node/src/import_php.rs`
gives a PHP node with a hub-only feature the role all-in-one, and `--role hub` writes a
configuration of the role hub. Neither may start `imedge` any longer. Until the switch of
`docs/plan/hub/22-switch-and-rollback-of-the-hub.md` teaches the hub's program to import the hub,
the migration refuses such a PHP node, and the roles hub and all-in-one given by `--role`, with a
message that names `imedge-hub` and says that the hub's switch imports the hub. It still writes
nothing for such a node. These tests change, each for that reason:

- `crates/imedge-node/tests/import_php.rs`, the full import that asserts the role all-in-one
  (about line 226) and starts the node when the build carries that role (about line 271): its
  fixture loses the hub-only feature, or the test splits into an edge import and a refusal;
- the same file, the import whose disabled inventory feature keeps the node off the edge (about
  line 356): it asserts the refusal that names `imedge-hub`, which still keeps the node off the
  edge (ARC-roles-by-composition §4);
- the same file, `the_role_may_be_given` (`--role hub`): it gives the role edge;
- `crates/imedge-adapter-compat/src/node.rs`, `each_role_lists_the_features_of_its_work` (about
  line 352): the features of the roles the edge's program no longer runs go or move to the hub,
  as the session's split of the shared code decides.

The build script builds and tests `imedge` and `imedge-hub` statically, and a `cargo tree` check
keeps each composition crate off the other and off the adapters only the other wires
(ARC-roles-by-composition, *Enforcement*). The build of the hub with the MySQL mode is added by
`docs/plan/hub/16-mysql-mode-opens-the-php-hub-database.md`, which brings that feature.

Packaging the hub is not in this ticket's scope: `packaging/` gains no unit, service account, or
install step for `imedge-hub` here, and the edge's files there stay as they are. The hub's unit and
install step come with `docs/plan/hub/21-shadow-operation-of-the-hubs.md`, whose installation puts
`imedge-hub` and its unit in place. The service account comes from the ADR on the hub's service
account and local sockets that `docs/plan/hub/02-hub-store-in-sqlite.md` builds on (clause 1 of
`API-mysql-hub-serves-local-socket`).

Once this lands, the *Observed* of the backlog entry on the paused test run of the hub feature no
longer holds, since the feature is gone. The maintainer did not take that entry into this plan
(2026-11-30): the session leaves the entry as it is and names in its hand-off what the change
means for it.

## Acceptance criteria

- [ ] Given a configuration of the role hub, when `imedge-hub` starts as a process, then it
      reports ready to systemd, and it stops cleanly on SIGTERM.
- [ ] Given a configuration of the role hub, when `imedge` loads it, then it refuses with a message
      that names `imedge-hub`.
- [ ] Given a configuration of the role all-in-one, when `imedge` loads it, then it refuses with a
      message that names `imedge` and `imedge-hub` as the two services of such a host.
- [ ] Given a PHP node with an enabled or configured hub-only feature, when `imedge migrate-php`
      imports it, then it refuses with a message that names `imedge-hub`, exits non-zero, and
      writes no configuration.
- [ ] Given a PHP node and `--role hub` or `--role all-in-one`, when `imedge migrate-php` runs,
      then it refuses with the same message.
- [ ] Given a PHP edge node, when `imedge migrate-php` imports it, then it writes the same
      configuration as before the change.
- [ ] Given the workspace, when `scripts/check-build.sh` runs, then it builds `imedge` and
      `imedge-hub` statically for x86_64 and aarch64 musl, links no shared library into either,
      and tests both.
- [ ] Given a composition crate that depends on the other, or on an adapter only the other wires,
      when the `cargo tree` check of the build script runs, then it fails, as its self-test shows.
- [ ] Given the change, when the architecture test reads the workspace, then it knows the hub's
      composition crate, and its search for the names ARC-php-hub-rows-in-adapter §6 guards
      covers it.

## Read first

- Touches: `crates/imedge-hub/` (new), `Cargo.toml`, `crates/imedge-node/Cargo.toml`,
  `crates/imedge-node/src/config.rs`, `crates/imedge-node/src/composition.rs`,
  `crates/imedge-node/src/import_php.rs`, `crates/imedge-node/tests/import_php.rs`,
  `crates/imedge-node/tests/architecture.rs`, `crates/imedge-adapter-compat/src/node.rs`,
  `crates/imedge-domain/src/node.rs`, `crates/imedge-app/`, `deny.toml`,
  `scripts/check-build.sh`, `scripts/test-check-build.sh`, `docs/CONVENTIONS.md`,
  `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md` (*Composition root*, *Node role*)
- ARC-roles-by-composition (whole), SEC-no-system-libraries, OPS-rust-stable-cargo.
- Glossary: **Hub node**, **Node role**, **Composition root**.
- The golden path: `run_node`, `composition::run`, and the process test
  `crates/imedge-node/tests/service.rs`, as `docs/ARCHITECTURE.md` (*Golden path*) describes.
- The seam: the program as a process; the configuration tests of the edge's program; the import
  tests of `imedge migrate-php`; the build script's self-test.

## Blocked by

- None (can start immediately)

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion: the process test, the configuration and import tests, and the build
  script with its self-test.
- The scope is the new crate, the roles of the edge's composition crate, and the build; a wrong
  result costs one revert of the ticket's commits on the `feat/` branch. No edge node in the field
  changes, since the release that carries it waits for the human's merge.
- It touches the data migration path of `imedge migrate-php`, which that ADR's clause 8 lets run
  unattended; the review checks it against the threats of the specification. It decides no ADR and
  changes no specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): every ticket of this plan
  shares the hub's composition crate and `docs/ARCHITECTURE.md`, so none runs beside it.
- A wrong result shows as an edge configuration that no longer imports or starts, or a `cargo
  tree` check that passes a wrong dependency in its self-test. The unchanged import of a PHP edge
  node and the green self-test prove it right.
- Stop when a static musl build of either program fails for a reason outside this change, when the
  split needs a decision ARC-roles-by-composition does not cover, or when `scripts/check-all.sh`
  stays red three times for the same cause; then leave the state here and hand off.
