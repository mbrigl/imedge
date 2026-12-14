# Architecture Decision Records

This directory contains all Architecture Decision Records (ADRs) for this project. Accepted ADRs are
**binding** for humans and coding agents alike (see [`AGENTS.md`](../../AGENTS.md) in the repository
root). ADRs derive from the specification in [`docs/SPECIFICATION.md`](../SPECIFICATION.md).

## Mechanics

The rules live in three `NUC-` ADRs.
[NUC-decisions-are-proposed-then-accepted](NUC-decisions-are-proposed-then-accepted.md) decides
when an ADR is written, how it is developed, who flips its status, and that an accepted one is
immutable. [NUC-adrs-are-named-by-category](NUC-adrs-are-named-by-category.md) decides how it is
named, cited, superseded, and indexed. [NUC-base-is-fixed](NUC-base-is-fixed.md) decides the fixed
base. This section carries only the mechanics of the record;
[`scripts/check-docs.sh`](../../scripts/check-docs.sh) names in its header which of them it
verifies.

- **File.** Copy [`template.md`](template.md) to `<CAT>-<slug>.md` and head it
  `# <CAT>-<slug>: <title>`, the category from the [list](#categories). The author picks the
  identifier when creating the file, and it never changes or returns
  ([NUC-adrs-are-named-by-category §1](NUC-adrs-are-named-by-category.md)).
- **Wording.** The *Decision* and the *Enforcement* follow the writing rule of
  [`AGENTS.md` §4](../../AGENTS.md#4-working-style).
- **Index.** The tables below list the project's ADRs, grouped by category, and no `NUC-` ADR
  ([NUC-adrs-are-named-by-category §5](NUC-adrs-are-named-by-category.md)). They change in the same
  commit as the ADR they describe, for additions, supersessions, and status flips alike. The status
  is shown via the legend's bullet and the ADR's `Applies to` header is mirrored verbatim in its own
  column. The index routes a reader from a change to the decisions that bind it, so a row says what
  its ADR governs without the file being opened. Two tables keep what a session reads apart from
  what it looks up: an accepted or proposed ADR sits under **Binding**, a superseded or rejected one
  under **Superseded and rejected**, and a status flip moves the row.
- **Identifiers are permanent once on `main`.** A normalization keeps them, and only a merged or
  split ADR takes a new one
  ([NUC-decisions-are-proposed-then-accepted §8](NUC-decisions-are-proposed-then-accepted.md)).
  Between two normalizations, never rename, delete, or merge an ADR there: other ADRs, commits
  (`Implements <CAT>-<slug>`), and code cite it. A superseded ADR keeps its file and its body. The
  superseding ADR's `Supersedes` field names it from the proposal on; its `Status` line flips to
  `⚪ superseded by <CAT>-<slug>` in the change where a human accepts the successor
  ([NUC-adrs-are-named-by-category §4](NUC-adrs-are-named-by-category.md)), its index row moving
  with it.
- **Between normalizations, sprawl is curbed by supersession, never by editing.** One ADR may
  supersede several whose decisions have grown into one. Its `Supersedes` field names each, and
  each flips its status when the superseding ADR is accepted, so the set an agent reads shrinks
  while every identifier and every body stays.
- **A normalization restates the record**
  ([NUC-decisions-are-proposed-then-accepted §8](NUC-decisions-are-proposed-then-accepted.md)).
  - **Start.** The tree has no proposed ADR, no feature spec or ticket under `docs/plan/`, and
    green checks.
  - **Steps.** Three, in this order on one branch, each handed to the human and confirmed
    before the next begins: the restated specification, whose `G-n` and `Q-n` run from 1; the
    supersessions it calls for; and the restated record. The record begins once the human has
    decided each supersession. One pull request lands them, merged by a human.
  - **Identifiers.** An ADR restated alone keeps its identifier; a merged or split one takes a
    new one. The `NUC-` files stay as the release brought them.
  - **Clauses.** Every clause of an old ADR lives on in one new ADR. The hand-off of the
    record lists each clause with the new ADR that carries it.
  - **Header.** A new ADR keeps the status of the ADRs it restates. Its `Deciders` name all of
    theirs, its `Date` is the latest of theirs, and it has no `Supersedes` field. In an
    adoption, an ADR the project had accepted stays accepted. A decision found outside any
    record enters as proposed.
  - **Dead ADRs.** Superseded and rejected ADRs are deleted. What one of them chose, and why it
    did not stand, becomes an entry under *Alternatives considered* in the new ADR that governs
    its topic.
  - **References.** Each step moves its references with a map, old to new, applied by the map
    script of the `normalize` skill. The map stands in the hand-off, and in the commit body under a
    line that reads `ADR map:` alone, and in no document. A commit older than the normalization
    cites the identifiers it had then.
- **Cite only what exists.** Every citation, `<CAT>-<slug>` or a clause `<CAT>-<slug> §n`, names a
  file already in this directory. An anticipated follow-up is described by topic ("a follow-up ADR
  on session storage"). What counts as a citation, and its form in Markdown, is
  [NUC-adrs-are-named-by-category §6](NUC-adrs-are-named-by-category.md).

## Index

**The base:** the template's `NUC-` ADRs in this directory, each named with its blob in
[`NUC.blobs`](NUC.blobs), as `AGENTS.md` is. They bind like any ADR in force, and a project
extends or narrows a clause in an ADR of its own, never edits one
([NUC-base-is-fixed §1](NUC-base-is-fixed.md)).

### Categories

The category of an identifier says what its decision is about
([NUC-adrs-are-named-by-category §2](NUC-adrs-are-named-by-category.md)). The fixed ones:

- **NUC** — the template's own ADRs, reserved to the template repository.
- **SEC** — security.
- **OPS** — build, release, deployment, and operation.
- **API** — interfaces the system offers and consumes, adapters among them.

The project's own follow here, each in the same form with one line on what it holds:

- **ARC** — the structure of the code and of the running node: shape, roles, scenarios.
- **DAT** — where data lives and how it flows: measurements, inventory, change streams, flows.

**Status legend:** 🟢 accepted · 🟡 proposed · 🔴 rejected · ⚪ superseded

### Binding

The decisions in force: accepted, and proposed ones that bind the work implementing them. This
is the table a session reads.

| ADR | Title | Applies to | Status |
|-----|-------|------------|--------|
| [API-hub-calls-edge-nodes](API-hub-calls-edge-nodes.md) | The hub calls its edge nodes with typed calls, bounded in size and time, held to the node's tenant at each hub | the calls and the questions for the health over the hub link, the message kinds Call, Answer, ReadHealth, and HealthReport of `imedge-link`, `calls.rs`, the request bounds of `management.rs`, and the walks, runs, and polls of `snmp_management.rs` in `imedge-app`, the calls in `imedge-adapter-hub-link` and `imedge-adapter-node-link`, the hub's pace of assignments in `imedge-adapter-node-link`, the special operations of the REST adapter that call edge nodes, and the calls of the hub's local socket in `hub.rs` of `imedge-adapter-compat` | 🟢 accepted |
| [API-hub-link-drops-deleted-nodes](API-hub-link-drops-deleted-nodes.md) | The Rust hub and Rust edge nodes speak a versioned protocol of their own, and the hub drops a node deleted while linked | the hub link between the Rust hub and Rust edge nodes, its shared crate `imedge-link`, the adapters `imedge-adapter-hub-link` and `imedge-adapter-node-link`, the registration of nodes in `hub_link.rs` of `imedge-app`, and the hub settings of the node configuration | 🟢 accepted |
| [API-icinga-via-compat-adapter](API-icinga-via-compat-adapter.md) | Icinga Web 2 is served by a compat RPC adapter | the compat RPC adapter and the local socket /run/imedge/node.sock | 🟢 accepted |
| [API-mixed-operation-compatible](API-mixed-operation-compatible.md) | Rust edge nodes speak the protocol of the PHP hub | the mesh protocol, the calls a PHP hub makes to a node, change stream entries and positions, and RRD files | 🟢 accepted |
| [API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md) | The hub runs as its own user with an admin socket, serves the local socket in MySQL mode alone, and the edge node beside it moves off it | the hub's service user imedge-hub, its state directory /var/lib/imedge-hub, its admin socket /run/imedge-hub/admin.sock and the hub's command line that calls it, the local socket /run/imedge/node.sock and its directory on a host that runs the hub, the group imedge-web, the compat RPC of the hub, the socket setting of the edge node on such a host, and the units and tmpfiles entries of both programs | 🟢 accepted |
| [API-node-renews-over-hub-link](API-node-renews-over-hub-link.md) | An edge node asks the hub over its hub link to renew its certificate | the renewal of a node certificate over the hub link, the message kinds RenewCertificate and CertificateRenewed and the kinds of the Welcome of `imedge-link`, `renew.rs` of `imedge-adapter-hub-link`, the renewal in `imedge-adapter-node-link`, `Renewal` in `enrollment.rs` of `imedge-app`, and `renewal.rs` of `imedge-node` | 🟢 accepted |
| [API-versioned-rest-management](API-versioned-rest-management.md) | The management port is offered as a versioned REST interface for every client, Icinga Web 2 included | the REST adapter and the management port | 🟢 accepted |
| [ARC-composition-roots-only-wire](ARC-composition-roots-only-wire.md) | Ports and adapters, wired by a composition root per role | all crates under crates/ | 🟢 accepted |
| [ARC-php-schema-in-shared-crate](ARC-php-schema-in-shared-crate.md) | The PHP hub's schema is translated in one shared crate, and its mesh stays in the edge's adapter | the crates `imedge-adapter-php-hub`, `imedge-php-schema`, and `imedge-adapter-php-mysql`, scenario destinations, inventory records in the domain and the state store, the peer link of an edge node in step 1, and the hub's local socket in MySQL mode | 🟢 accepted |
| [ARC-protocol-neutral-scenarios](ARC-protocol-neutral-scenarios.md) | Scenarios separate source, mapping, and destination | scenarios, collectors, and the mapping in the domain | 🟢 accepted |
| [ARC-roles-by-composition](ARC-roles-by-composition.md) | Edge and hub are compositions in crates and programs of their own | crates/imedge-node, the composition crate of the hub, and the node configuration | 🟢 accepted |
| [DAT-central-store-own-schema](DAT-central-store-own-schema.md) | The hub keeps the central inventory in an embedded SQLite database with a schema of its own | the SQLite adapter of the inventory repository and the configuration source, its schema and migrations, and the import from the MySQL database of a PHP hub | 🟢 accepted |
| [DAT-embedded-store-replaces-redis](DAT-embedded-store-replaces-redis.md) | An embedded store replaces Redis | the state store, the change stream, and messaging between components | 🟢 accepted |
| [DAT-flows-only-aggregated](DAT-flows-only-aggregated.md) | Flows are kept only as aggregated measurements | flow collectors and flow data | 🟡 proposed |
| [DAT-icinga-measurements-optionally-to-clickhouse](DAT-icinga-measurements-optionally-to-clickhouse.md) | The hub exports the measurements of Icinga to ClickHouse only when configured | the export of the hub's measurements to ClickHouse, the adapter `crates/imedge-adapter-clickhouse/`, its settings and its password in the hub's configuration, and the bans of deny.toml for the export's crates | 🟢 accepted |
| [DAT-metrics-local-sensor-value-travels](DAT-metrics-local-sensor-value-travels.md) | Measurements stay on the node, but a sensor's current value travels with its inventory record to either hub | the measurement path from collectors to the metric store, and what a node sends over a peer link or the hub link | 🟢 accepted |
| [DAT-mysql-mode-ends-with-rest](DAT-mysql-mode-ends-with-rest.md) | The hub optionally runs on the PHP hub's MySQL database, without traps, Icinga ingest, or backup, until Icinga Web 2 uses REST | the MySQL adapter of the inventory repository and the configuration source, the store setting of the hub, the switch of the hub in MySQL mode, what a hub in MySQL mode serves, ingests, forwards, and backs up, and the end of the MySQL mode | 🟢 accepted |
| [OPS-actions-by-major-tag](OPS-actions-by-major-tag.md) | Workflows keep referencing actions by major version tag | .github/workflows/ | 🟢 accepted |
| [OPS-async-snmp-patched-locally](OPS-async-snmp-patched-locally.md) | async-snmp is patched locally until upstream fixes DES padding | vendor/, the `[patch.crates-io]` and `exclude` entries of Cargo.toml, and the async-snmp entry of Cargo.lock | 🟢 accepted |
| [OPS-cargo-tests-name-all-failures](OPS-cargo-tests-name-all-failures.md) | Rust stable with Cargo, clippy, rustfmt, and cargo-deny, whose test command names every failing test | all Rust code, Cargo.toml, Cargo.lock, rust-toolchain.toml, deny.toml, and scripts/check-build.sh | 🟢 accepted |
| [OPS-claude-code-human-merges](OPS-claude-code-human-merges.md) | Claude Code works the plan in one run, a fresh session reviews each ticket, a human merges at the end | every change and every session in this repository | 🟢 accepted |
| [OPS-claude-code-splits-reviews](OPS-claude-code-splits-reviews.md) | Claude Code works the plan in one run, a ticket of a protected part gets a review of its own, the others share the review of the branch, a human merges at the end | every change and every session in this repository | 🟡 proposed |
| [OPS-crates-chosen-per-port](OPS-crates-chosen-per-port.md) | Each port has one chosen crate | the adapter crates and their dependencies | 🟢 accepted |
| [OPS-devcontainer-carries-arm64-musl-headers](OPS-devcontainer-carries-arm64-musl-headers.md) | The Dev Container and CI carry the musl headers of arm64, so that SQLite builds for aarch64 | .devcontainer/, bench/setup.sh, the build job of .github/workflows/checks.yml, and the C flags of the aarch64 musl build in scripts/check-build.sh | 🟢 accepted |
| [OPS-edges-switch-one-by-one](OPS-edges-switch-one-by-one.md) | Edge nodes switch one at a time against the PHP hub | the migration command of an edge node, the rollout runbook, the rollback script, and the mixed operation of step 1 | 🟢 accepted |
| [OPS-hub-link-crates-chosen](OPS-hub-link-crates-chosen.md) | The hub link has crates chosen of its own | the crate `imedge-link`, the adapters `imedge-adapter-hub-link` and `imedge-adapter-node-link`, their dependencies, and deny.toml | 🟢 accepted |
| [OPS-node-and-hub-released-apart](OPS-node-and-hub-released-apart.md) | The edge node and the hub are released apart, each by a tag of its own, as static archives that a workflow drafts | the versions of `crates/imedge-node/Cargo.toml` and `crates/imedge-hub/Cargo.toml`, the tags `node-v*` and `hub-v*`, `packaging/release.sh`, `packaging/notices.py`, `packaging/licenses/`, `scripts/test-release.sh`, `.github/workflows/release.yml`, the option `--hub` of `packaging/install.sh`, and its installation of an archive's `licenses/` | 🟢 accepted |
| [OPS-snmp-client-sockets-without-reuseaddr](OPS-snmp-client-sockets-without-reuseaddr.md) | The vendored async-snmp binds its client sockets without SO_REUSEADDR | the third local change of `vendor/async-snmp/`, the option `SO_REUSEADDR` of the UDP sockets that `UdpTransportBuilder::build` binds, every UDP socket that `imedge-adapter-snmp` binds or takes, and the option on the trap socket that `passed_udp_socket` of `imedge-adapter-systemd` takes | 🟢 accepted |
| [OPS-trap-socket-passed-by-systemd](OPS-trap-socket-passed-by-systemd.md) | systemd binds the trap port and the node keeps that one socket | `packaging/imedge-traps.socket` and its installation, the capabilities of `packaging/imedge.service`, `activation.rs` of `imedge-adapter-systemd` and its crate `listenfd`, the socket of the trap receiver in `imedge-adapter-snmp`, the stop of the node in `packaging/imedge-rollback-php.sh`, and the second local change of `vendor/async-snmp` | 🟢 accepted |
| [SEC-collectors-only-read](SEC-collectors-only-read.md) | Collectors only read from monitored devices, and the clauses of operational technology wait for an OT collector | every collector that talks to a monitored device | 🟢 accepted |
| [SEC-hub-ca-one-online-key](SEC-hub-ca-one-online-key.md) | The hub's CA is one online ECDSA CA whose key lies in a file of the hub | the CA of the hub, its private key and certificate, their creation and backup, the hub's own node certificate, the takeover of the PHP hub's CA at the switch, and the trust of an edge node in the hub's CA | 🟢 accepted |
| [SEC-hub-credential-key-in-file](SEC-hub-credential-key-in-file.md) | The hub seals credentials at rest with a key file apart from its database | the key of the credentials at rest on a hub in SQLite mode, its file, its creation, its rotation, and its backup, and the sealing of credentials in the SQLite adapter | 🟢 accepted |
| [SEC-mesh-commands-refuse-root](SEC-mesh-commands-refuse-root.md) | The commands of the PHP mesh refuse to run as root | `imedge csr`, `imedge certificate`, and `imedge trust` without `--hub-link`: `certificate_command` and `refuse_mesh_as_root` of `crates/imedge-node/src/main.rs` | 🟢 accepted |
| [SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md) | Peer links verify node identity and roles in the certificate | peer links, node certificates, the CA, and every remote procedure call | 🟢 accepted |
| [SEC-no-system-libraries](SEC-no-system-libraries.md) | Rust before C, and no system libraries | every dependency in Cargo.toml and Cargo.lock | 🟢 accepted |
| [SEC-rest-over-tls-in-hub](SEC-rest-over-tls-in-hub.md) | The hub serves its REST interface over TLS itself, plain HTTP on a loopback address alone | the listener of the REST interface, the section `[rest]` of the hub's configuration, its certificate and key, and the TLS of the REST adapter | 🟢 accepted |
| [SEC-rest-tokens-per-tenant](SEC-rest-tokens-per-tenant.md) | REST clients authenticate with API tokens bound to one tenant | the REST adapter, its authentication, and the storage of API tokens on the hub | 🟢 accepted |
| [SEC-root-checks-helper-peers](SEC-root-checks-helper-peers.md) | An adapter sends a helper it started no command before the peer of its socket shows the helper's process | the connections to the socket of an rrdcached that a metric store started, in `daemon.rs`, `rrdcached.rs`, and `store.rs` of `crates/imedge-adapter-rrd/src/`; the connection of a dump reader to the socket of its Redis server, `DumpReader::start` of `crates/imedge-adapter-php-hub/src/php_node.rs`; and the program the migration starts as a dump's Redis server, `bench/redis-server-shim` among them | 🟢 accepted |
| [SEC-root-gives-what-it-made](SEC-root-gives-what-it-made.md) | A command run as root gives the service user only what its walk made, on the descriptor the walk opened | the commands of the edge's program that run as root and give files to the service user `imedge`, which are `enroll`, `csr`, `certificate`, and `trust` with `--hub-link`, and `migrate-php`; `enrollment.rs`, `certificates.rs`, `migrate_php.rs`, `no_follow.rs`, `service_user.rs`, and `owner_as` of `main.rs` in `crates/imedge-node/src/`; `open_metric_stores_through` of `composition.rs` there, which only the migration calls; the opening of a metric store and the writing of its inventory in `crates/imedge-adapter-rrd/` where the migration runs; and the private directory of a dump reader and its copy of a dump in `crates/imedge-adapter-php-hub/src/php_node.rs` | 🟢 accepted |
| [SEC-root-refuses-third-user-directories](SEC-root-refuses-third-user-directories.md) | A command run as root refuses a directory of a third local user | the walks of `crates/imedge-node/src/no_follow.rs` that SEC-root-refuses-world-writable-directories applies to, which are `check`, `open_given`, `open_directory_at`, `make_private`, `read_file`, and `list`, and their check `Walker::may_pass`, reached through `Walker::may_write_below` and `walk_reading`, with `home_of`; the walk of `ready_store` and `NoFollow` in `crates/imedge-node/src/migrate_php.rs`; `import` and its reads in `crates/imedge-node/src/import_php.rs`; and `import_node` of `crates/imedge-node/src/main.rs` | 🟢 accepted |
| [SEC-root-refuses-world-writable-directories](SEC-root-refuses-world-writable-directories.md) | A command run as root refuses a directory that every user may write to without the sticky bit | the walks of `crates/imedge-node/src/no_follow.rs` through which the commands of SEC-root-gives-what-it-made write or give as root, which are `check`, `open_given`, `open_directory_at`, and `make_private`; the reads `read_file` and `list` there where the migration or `import-php` reads the PHP node's files as root; the walk of `ready_store`, the `NodeFiles` of the migration, `NoFollow`, and `configuration` in `crates/imedge-node/src/migrate_php.rs`; `import` and its reads in `crates/imedge-node/src/import_php.rs`; and `import_node` of `crates/imedge-node/src/main.rs` | 🟢 accepted |
| [SEC-root-walks-named-paths](SEC-root-walks-named-paths.md) | A command run as root walks to the files the operator names by path | the files the operator names by path to the edge's program, outside the walk of SEC-root-gives-what-it-made: `--output` of `init`, `import-php`, and `migrate-php`, by `write_output` of `crates/imedge-node/src/main.rs` and `crates/imedge-node/src/output.rs`; the configuration that `hub follow` and `hub accept` read and replace, in `crates/imedge-node/src/hub_command.rs`, and their wiring, `init_trusts`, `hub_command`, and `read_table` of `crates/imedge-node/src/main.rs`; the files of `--env-file`, by `read_socket` of `crates/imedge-node/src/import_php.rs`; `read_named`, `check_new_named`, `write_new_named`, `replace_named`, and `Walker::of` of `crates/imedge-node/src/no_follow.rs`; `AsRoot` of `crates/imedge-node/src/service_user.rs`; and the source test of the gives in `crates/imedge-node/tests/architecture.rs` | 🟢 accepted |
| [SEC-root-walks-to-the-configuration](SEC-root-walks-to-the-configuration.md) | The edge's commands read and rewrite the configuration through the walk | the configuration that `--config` names to `enroll`, `csr`, `certificate`, `trust`, and `rpc` without `--socket`: `enroll` and `add_section` of `crates/imedge-node/src/enrollment.rs`; `Config::load_named` and `Config::read_named` of `crates/imedge-node/src/config.rs`; and the wiring `enroll`, `enroll_with`, `certificate_command`, and `rpc_socket` of `crates/imedge-node/src/main.rs` | 🟢 accepted |
| [SEC-rrdtool-reaches-rrdcached-without-root](SEC-rrdtool-reaches-rrdcached-without-root.md) | rrdtool reaches the socket of an rrdcached only in imedge-hub compare run without root | `Rrdtool::run` and `files_read` of `crates/imedge-adapter-rrd/src/rrdtool.rs`; the rrdtool commands of `RrdStore` in `crates/imedge-adapter-rrd/src/store.rs`, which are `rrdtool`, `summarize`, and `run_flushed`; `RrdFileReader::run` and `RrdFileReader::flush` of `crates/imedge-adapter-rrd/src/files.rs`; the `rrdtool fetch` of `crates/imedge-adapter-php-hub/src/bin/imedge-shadow-compare.rs`; and `compare` and `refuse_root` of `crates/imedge-hub/src/main.rs` | 🟢 accepted |
| [SEC-tokens-name-node-until-switch](SEC-tokens-name-node-until-switch.md) | A new node enrolls with a one-time token that only the hub's command issues, and that names its node until the mark of the switch | the enrollment of a node at the hub's CA, its one-time tokens, their issue and their storage on the hub, the mark of the switch in the hub's configuration, the switch in either mode and the import that ends the MySQL mode where they write that mark, the renewal of a node certificate, the listener of the hub link, and the enrollment command of the edge's program | 🟢 accepted |

### Superseded and rejected

The record of what was decided against or replaced: read one when a change touches what it
governed, to learn why the current decision stands. A row moves here in the change that
flips its status.

| ADR | Title | Applies to | Status |
|-----|-------|------------|--------|
| [API-hub-node-protocol](API-hub-node-protocol.md) | The Rust hub and Rust edge nodes speak a versioned protocol of their own | the hub link between the Rust hub and Rust edge nodes, its shared crate `imedge-link`, the adapters `imedge-adapter-hub-link` and `imedge-adapter-node-link`, and the hub settings of the node configuration | ⚪ superseded |
| [ARC-hexagonal-ports-adapters](ARC-hexagonal-ports-adapters.md) | The code is shaped as ports and adapters | all crates under crates/ | ⚪ superseded |
| [ARC-php-hub-rows-in-adapter](ARC-php-hub-rows-in-adapter.md) | Everything a node does for the PHP hub sits in one adapter | the crate `crates/imedge-adapter-php-hub/`, scenario destinations, inventory records in the domain and the state store, and the peer link of an edge node in step 1 | ⚪ superseded |
| [DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md) | The hub optionally runs on the PHP hub's MySQL database | the MySQL adapter of the inventory repository and the configuration source, the store setting of the hub, and the switch of the hub in MySQL mode | ⚪ superseded |
| [DAT-metrics-stay-local](DAT-metrics-stay-local.md) | Measurements stay on the node that collects them | the measurement path from collectors to the metric store | ⚪ superseded |
| [DAT-metrics-stay-local-sensor-excepted](DAT-metrics-stay-local-sensor-excepted.md) | Measurements stay on the node, but the sensor row of the PHP hub | the measurement path from collectors to the metric store, and what a node sends over a peer link | ⚪ superseded |
| [OPS-rust-devcontainer-image](OPS-rust-devcontainer-image.md) | The Dev Container uses the Rust image of Dev Containers | .devcontainer/ | ⚪ superseded |
| [OPS-rust-stable-cargo](OPS-rust-stable-cargo.md) | Rust stable with Cargo, clippy, rustfmt, and cargo-deny | all Rust code, Cargo.toml, Cargo.lock, rust-toolchain.toml, deny.toml, and scripts/check-build.sh | ⚪ superseded |
| [OPS-trap-port-by-socket-activation](OPS-trap-port-by-socket-activation.md) | systemd binds the trap port and the node keeps that one socket | packaging/imedge-traps.socket and its installation, the capabilities of packaging/imedge.service, `activation.rs` of `imedge-adapter-systemd` and its crate `listenfd`, the socket of the trap receiver in `imedge-adapter-snmp`, the stop of the node in packaging/imedge-rollback-php.sh, and the second local change of vendor/async-snmp | ⚪ superseded |
| [SEC-device-access-read-only](SEC-device-access-read-only.md) | Collectors only read from monitored devices | every collector that talks to a monitored device | ⚪ superseded |
| [SEC-enrollment-on-hub-link-port](SEC-enrollment-on-hub-link-port.md) | A new node enrolls with its one-time token on the port of the hub link | the enrollment of a node at the hub's CA, its one-time tokens and their storage on the hub, the renewal of a node certificate, the listener of the hub link, and the enrollment command of the edge's program | ⚪ superseded |
| [SEC-enrollment-tokens-by-hub-command](SEC-enrollment-tokens-by-hub-command.md) | A new node enrolls with a one-time token that only the hub's command issues | the enrollment of a node at the hub's CA, its one-time tokens and their storage on the hub, the renewal of a node certificate, the listener of the hub link, and the enrollment command of the edge's program | ⚪ superseded |
