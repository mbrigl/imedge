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
the rules `docs/adr-` hold them.

- **File.** Copy [`template.md`](template.md) to `<CAT>-<slug>.md` and head it
  `# <CAT>-<slug>: <title>`, the category from the [list](#categories). The identifier follows
  [NUC-adrs-are-named-by-category §1](NUC-adrs-are-named-by-category.md).
- **Wording.** The *Decision* and the *Enforcement* follow the writing rule of
  [`AGENTS.md` §4](../../AGENTS.md#4-working-style).
- **Index.** The tables below follow
  [NUC-adrs-are-named-by-category §5](NUC-adrs-are-named-by-category.md). A row lets a reader
  route a change to the decisions that bind it without opening the file.
- **Supersession.** The successor's `Supersedes` field and the old ADR's status line
  `⚪ superseded by <CAT>-<slug>` name each other, as
  [NUC-adrs-are-named-by-category §4](NUC-adrs-are-named-by-category.md) says. One ADR that
  supersedes several shrinks the set an agent reads, while the old files stay until a
  normalization
  ([NUC-decisions-are-proposed-then-accepted §6](NUC-decisions-are-proposed-then-accepted.md)).
- **Normalization.** The rules are
  [NUC-decisions-are-proposed-then-accepted §8](NUC-decisions-are-proposed-then-accepted.md), and
  the order of work is the `normalize` skill, and `nuc remap` moves the references.
- **Citations.** What counts as a citation, and its form in Markdown, is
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
| [API-hub-link-protocol](API-hub-link-protocol.md) | The Rust hub and Rust edge nodes speak a versioned protocol of their own over the hub link | the hub link between the Rust hub and Rust edge nodes, its crate `imedge-link`, the adapters `imedge-adapter-hub-link` and `imedge-adapter-node-link`, the registration of nodes in `hub_link.rs` and `Renewal` in `enrollment.rs` of `imedge-app`, `renewal.rs` of `imedge-node`, and the hub settings of the node configuration | 🟢 accepted |
| [API-icinga-via-compat-adapter](API-icinga-via-compat-adapter.md) | Icinga Web 2 is served by a compat RPC adapter | the compat RPC adapter and the local socket /run/imedge/node.sock | 🟢 accepted |
| [API-mixed-operation-compatible](API-mixed-operation-compatible.md) | Rust edge nodes speak the protocol of the PHP hub | the mesh protocol, the calls a PHP hub makes to a node, change stream entries and positions, and RRD files | 🟢 accepted |
| [API-mysql-hub-serves-local-socket](API-mysql-hub-serves-local-socket.md) | The hub runs as its own user with an admin socket, serves the local socket in MySQL mode alone, and the edge node beside it moves off it | the hub's service user imedge-hub, its state directory /var/lib/imedge-hub, its admin socket /run/imedge-hub/admin.sock and the hub's command line that calls it, the local socket /run/imedge/node.sock and its directory on a host that runs the hub, the group imedge-web, the compat RPC of the hub, the socket setting of the edge node on such a host, and the units and tmpfiles entries of both programs | 🟢 accepted |
| [API-versioned-rest-management](API-versioned-rest-management.md) | The management port is offered as a versioned REST interface for every client, Icinga Web 2 included | the REST adapter and the management port | 🟢 accepted |
| [ARC-icinga-stays-at-the-edge](ARC-icinga-stays-at-the-edge.md) | Icinga is reached through adapters at the edge alone, and the protocol crates and the domain name no Icinga | the protocol crates, `crates/imedge-domain/`, and the SNMP, ICMP, TCP, trap, and discovery parts of `crates/imedge-app/`: `snmp.rs`, `snmp_collect.rs`, `snmp_targets.rs`, `snmp_management.rs`, `traps.rs`, `discovery.rs`, and the port traits `PollCollector`, `SnmpPort`, `DiscoveryPort`, `TrapStore`, and `TrapEvents` of `ports.rs` | 🟢 accepted |
| [ARC-php-schema-in-shared-crate](ARC-php-schema-in-shared-crate.md) | The PHP hub's schema is translated in one shared crate, and its mesh stays in the edge's adapter | the crates `imedge-adapter-php-hub`, `imedge-php-schema`, and `imedge-adapter-php-mysql`, scenario destinations, inventory records in the domain and the state store, the peer link of an edge node in step 1, and the hub's local socket in MySQL mode | 🟢 accepted |
| [ARC-roles-and-protocol-crates](ARC-roles-and-protocol-crates.md) | Ports and adapters, one composition root and program per role, protocol crates that know no core | all crates under `crates/`, and the node configuration | 🟢 accepted |
| [ARC-scenarios-neutral-in-domain](ARC-scenarios-neutral-in-domain.md) | Scenarios separate source, mapping, and destination, and stay in the domain | scenarios, collectors, and the mapping in the domain: `crates/imedge-domain/src/scenario.rs`, `crates/imedge-domain/src/scenario/`, `crates/imedge-domain/src/profile.rs`, `crates/imedge-domain/src/profile/`, `crates/imedge-domain/src/recorded_walk.rs`, `scenarios/`, `profiles/`, and the walks under `crates/imedge-domain/tests/` | 🟢 accepted |
| [DAT-central-store-own-schema](DAT-central-store-own-schema.md) | The hub keeps the central inventory in an embedded SQLite database with a schema of its own | the SQLite adapter of the inventory repository and the configuration source, its schema and migrations, and the import from the MySQL database of a PHP hub | 🟢 accepted |
| [DAT-embedded-store-replaces-redis](DAT-embedded-store-replaces-redis.md) | An embedded store replaces Redis | the state store, the change stream, and messaging between components | 🟢 accepted |
| [DAT-flows-only-aggregated](DAT-flows-only-aggregated.md) | Flows are kept only as aggregated measurements | flow collectors and flow data | 🟢 accepted |
| [DAT-icinga-measurements-optionally-to-clickhouse](DAT-icinga-measurements-optionally-to-clickhouse.md) | The hub exports the measurements of Icinga to ClickHouse only when configured | the export of the hub's measurements to ClickHouse, the adapter `crates/imedge-adapter-clickhouse/`, its settings and its password in the hub's configuration, and the bans of deny.toml for the export's crates | 🟢 accepted |
| [DAT-metrics-local-sensor-value-travels](DAT-metrics-local-sensor-value-travels.md) | Measurements stay on the node, but a sensor's current value travels with its inventory record to either hub | the measurement path from collectors to the metric store, and what a node sends over a peer link or the hub link | 🟢 accepted |
| [DAT-mysql-mode-ends-with-rest](DAT-mysql-mode-ends-with-rest.md) | The hub optionally runs on the PHP hub's MySQL database, without traps, Icinga ingest, or backup, until Icinga Web 2 uses REST | the MySQL adapter of the inventory repository and the configuration source, the store setting of the hub, the switch of the hub in MySQL mode, what a hub in MySQL mode serves, ingests, forwards, and backs up, and the end of the MySQL mode | 🟢 accepted |
| [OPS-actions-by-major-tag](OPS-actions-by-major-tag.md) | Workflows keep referencing actions by major version tag | .github/workflows/ | 🟢 accepted |
| [OPS-async-snmp-released-unpatched](OPS-async-snmp-released-unpatched.md) | async-snmp is built from its release on crates.io with no patch under any table, and the SNMP sockets keep SO_REUSEADDR off | `vendor/`, the `[patch]` tables and the `exclude` entry of `Cargo.toml`, the async-snmp entry of `Cargo.lock`, the SNMP protocol crate `crates/proto-snmp/` with its README and its test of the padding, the dependency entry by which a workspace outside this repository builds it, `scripts/check-outside-consumer.sh`, every UDP socket that `proto-snmp` or `imedge-adapter-snmp` binds or takes, and the option `SO_REUSEADDR` on the trap socket that `passed_udp_socket` of `imedge-adapter-systemd` takes | 🟢 accepted |
| [OPS-baseline-benchmark-on-instruction](OPS-baseline-benchmark-on-instruction.md) | The baseline benchmark runs on instruction, and no table declares it | `scripts/bench-baseline.sh`, the exit codes of `bench/baseline.py run`, the comment of `nuc.toml` that names the project's scripts run on instruction, and the table `Benchmark self-test` of `nuc.toml` | 🟢 accepted |
| [OPS-cargo-tests-name-all-failures](OPS-cargo-tests-name-all-failures.md) | Rust stable with Cargo, clippy, rustfmt, and cargo-deny, whose test command names every failing test | all Rust code, Cargo.toml, Cargo.lock, rust-toolchain.toml, deny.toml, and scripts/check-build.sh | 🟢 accepted |
| [OPS-claude-code-splits-reviews](OPS-claude-code-splits-reviews.md) | Claude Code works the plan in one run, a ticket of a protected part gets a review of its own, the others share the review of the branch, a human merges at the end | every change and every session in this repository | 🟢 accepted |
| [OPS-devcontainer-carries-arm64-musl-headers](OPS-devcontainer-carries-arm64-musl-headers.md) | The Dev Container and CI carry the musl headers of arm64, so that SQLite builds for aarch64 | .devcontainer/, bench/setup.sh, the build job of .github/workflows/checks.yml, and the C flags of the aarch64 musl build in scripts/check-build.sh | 🟢 accepted |
| [OPS-edges-switch-one-by-one](OPS-edges-switch-one-by-one.md) | Edge nodes switch one at a time against the PHP hub | the migration command of an edge node, the rollout runbook, the rollback script, and the mixed operation of step 1 | 🟢 accepted |
| [OPS-node-and-hub-released-apart](OPS-node-and-hub-released-apart.md) | The edge node and the hub are released apart, each by a tag of its own, as static archives that a workflow drafts | the versions of `crates/imedge-node/Cargo.toml` and `crates/imedge-hub/Cargo.toml`, the tags `node-v*` and `hub-v*`, `packaging/release.sh`, `packaging/notices.py`, `packaging/licenses/`, `scripts/test-release.sh`, `.github/workflows/release.yml`, the option `--hub` of `packaging/install.sh`, and its installation of an archive's `licenses/` | 🟢 accepted |
| [OPS-one-crate-per-port](OPS-one-crate-per-port.md) | Each port, those of the hub link included, has one chosen crate | the adapter crates and their dependencies, the crate `imedge-link`, the adapters `imedge-adapter-hub-link` and `imedge-adapter-node-link`, their dependencies, and `deny.toml` | 🟢 accepted |
| [OPS-pki-stays-until-mesh-ends](OPS-pki-stays-until-mesh-ends.md) | imedge-adapter-pki stays, and hivevm-pki and hivevm-tls are weighed again when the mixed operation has ended | `crates/imedge-adapter-pki/` and its dependencies | 🟢 accepted |
| [OPS-protocol-crates-here-unpublished](OPS-protocol-crates-here-unpublished.md) | The protocol crates stay unpublished in this workspace until their move, MIT-licensed with their notices | the protocol crates under `crates/`, their entries in `Cargo.toml` and `deny.toml`, their release, the `LICENSE`, `NOTICE.md`, and `license` field of each, and `THIRD-PARTY-NOTICES.md` where it names them | 🟢 accepted |
| [OPS-systemd-passes-one-trap-socket](OPS-systemd-passes-one-trap-socket.md) | systemd binds the trap port and the node keeps that one socket | `packaging/imedge-traps.socket` and its installation, the capabilities of `packaging/imedge.service`, `activation.rs` of `imedge-adapter-systemd` and its crate `listenfd`, the socket of the trap receiver in `imedge-adapter-snmp`, and the stop of the node in `packaging/imedge-rollback-php.sh` | 🟢 accepted |
| [OPS-uncached-crate-check-runs-offline](OPS-uncached-crate-check-runs-offline.md) | A check that needs a crate no build of the workspace fetches runs on instruction, offline, and no table declares it | the comment of `nuc.toml` that names the project's scripts run on instruction, and every check of this project that needs a crate no build of the workspace fetches | 🟢 accepted |
| [SEC-collectors-only-read](SEC-collectors-only-read.md) | Collectors only read from monitored devices, and the clauses of operational technology wait for an OT collector | every collector that talks to a monitored device | 🟢 accepted |
| [SEC-root-commands-walk-and-give](SEC-root-commands-walk-and-give.md) | A command run as root reaches files only through the walk, refuses unsafe directories, gives the service user only what it made, and the mesh commands refuse root | the commands of the edge's program that run as root, give files to the service user `imedge`, or reach a file the operator names by path: `crates/imedge-node/src/main.rs`, `crates/imedge-node/src/no_follow.rs`, `crates/imedge-node/src/service_user.rs`, `crates/imedge-node/src/output.rs`, `crates/imedge-node/src/config.rs`, `crates/imedge-node/src/enrollment.rs`, `crates/imedge-node/src/certificates.rs`, `crates/imedge-node/src/hub_command.rs`, `crates/imedge-node/src/import_php.rs`, `crates/imedge-node/src/migrate_php.rs`, and `open_metric_stores_through` of `crates/imedge-node/src/composition.rs`; the source test of the gives in `crates/imedge-node/tests/architecture.rs`; the opening of a metric store and the writing of its inventory in `crates/imedge-adapter-rrd/` where the migration runs; and the private directory of a dump reader and its copy of a dump in `crates/imedge-adapter-php-hub/src/php_node.rs` | 🟢 accepted |
| [SEC-helper-sockets-guarded](SEC-helper-sockets-guarded.md) | An adapter talks only to the helper it started, and rrdtool reaches rrdcached only without root | the connections to the socket of an rrdcached that a metric store started, in `daemon.rs`, `rrdcached.rs`, and `store.rs` of `crates/imedge-adapter-rrd/src/`; the connection of a dump reader to the socket of its Redis server, `DumpReader::start` of `crates/imedge-adapter-php-hub/src/php_node.rs`; the program the migration starts as a dump's Redis server, `bench/redis-server-shim` among them; `Rrdtool::run` and `files_read` of `crates/imedge-adapter-rrd/src/rrdtool.rs`; the rrdtool commands of `RrdStore` in `crates/imedge-adapter-rrd/src/store.rs`, which are `rrdtool`, `summarize`, and `run_flushed`; `RrdFileReader::run` and `RrdFileReader::flush` of `crates/imedge-adapter-rrd/src/files.rs`; the `rrdtool fetch` of `crates/imedge-adapter-php-hub/src/bin/imedge-shadow-compare.rs`; and `compare` and `refuse_root` of `crates/imedge-hub/src/main.rs` | 🟢 accepted |
| [SEC-hub-ca-one-online-key](SEC-hub-ca-one-online-key.md) | The hub's CA is one online ECDSA CA whose key lies in a file of the hub | the CA of the hub, its private key and certificate, their creation and backup, the hub's own node certificate, the takeover of the PHP hub's CA at the switch, and the trust of an edge node in the hub's CA | 🟢 accepted |
| [SEC-hub-credential-key-in-file](SEC-hub-credential-key-in-file.md) | The hub seals credentials at rest with a key file apart from its database | the key of the credentials at rest on a hub in SQLite mode, its file, its creation, its rotation, and its backup, and the sealing of credentials in the SQLite adapter | 🟢 accepted |
| [SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md) | Peer links verify node identity and roles in the certificate | peer links, node certificates, the CA, and every remote procedure call | 🟢 accepted |
| [SEC-no-system-libraries](SEC-no-system-libraries.md) | Rust before C, and no system libraries | every dependency in Cargo.toml and Cargo.lock | 🟢 accepted |
| [SEC-rest-tls-and-tenant-tokens](SEC-rest-tls-and-tenant-tokens.md) | The hub serves REST over TLS itself, to clients with tokens bound to one tenant | the REST adapter, its authentication and its TLS, the listener of the REST interface, the section `[rest]` of the hub's configuration with its certificate and key, and the storage of API tokens on the hub | 🟢 accepted |
| [SEC-tokens-name-node-until-switch](SEC-tokens-name-node-until-switch.md) | A new node enrolls with a one-time token that only the hub's command issues, and that names its node until the mark of the switch | the enrollment of a node at the hub's CA, its one-time tokens, their issue and their storage on the hub, the mark of the switch in the hub's configuration, the switch in either mode and the import that ends the MySQL mode where they write that mark, the renewal of a node certificate, the listener of the hub link, and the enrollment command of the edge's program | 🟢 accepted |

### Superseded and rejected

The record of what was decided against or replaced: read one when a change touches what it
governed, to learn why the current decision stands. A row moves here in the change that
flips its status.

| ADR | Title | Applies to | Status |
|-----|-------|------------|--------|
| [OPS-async-snmp-from-its-release](OPS-async-snmp-from-its-release.md) | async-snmp is built from its release on crates.io, and the SNMP sockets keep SO_REUSEADDR off | `vendor/`, which goes, the `[patch.crates-io]` and `exclude` entries of `Cargo.toml`, the async-snmp entry of `Cargo.lock`, the SNMP protocol crate `crates/proto-snmp/` with its README and its test of the padding, the dependency entry by which a workspace outside this repository builds it, `scripts/check-outside-consumer.sh`, every UDP socket that `proto-snmp` or `imedge-adapter-snmp` binds or takes, and the option `SO_REUSEADDR` on the trap socket that `passed_udp_socket` of `imedge-adapter-systemd` takes | ⚪ superseded by OPS-async-snmp-released-unpatched |
| [OPS-async-snmp-vendored-and-patched](OPS-async-snmp-vendored-and-patched.md) | async-snmp is built from a patched copy here, and every consumer names it | `vendor/`, the `[patch.crates-io]` and `exclude` entries of `Cargo.toml`, the async-snmp entry of `Cargo.lock`, the SNMP protocol crate `crates/proto-snmp/` with its README and its tests of the patched behaviour, the `[patch.crates-io]` entry of every workspace that builds it, every UDP socket that `proto-snmp` or `imedge-adapter-snmp` binds or takes, and the option `SO_REUSEADDR` on the trap socket that `passed_udp_socket` of `imedge-adapter-systemd` takes | ⚪ superseded by OPS-async-snmp-from-its-release |
| [OPS-outside-consumer-check-on-instruction](OPS-outside-consumer-check-on-instruction.md) | A check that needs a crate no build of the workspace fetches runs on instruction, offline | `scripts/check-outside-consumer.sh`, the comment of `nuc.toml` that names the project's scripts run on instruction, the table `Outside consumer self-test` of `nuc.toml`, and every check of this project that needs a crate no build of the workspace fetches | ⚪ superseded by OPS-uncached-crate-check-on-instruction |
| [OPS-protocol-crates-here-under-mit](OPS-protocol-crates-here-under-mit.md) | The protocol crates start in this workspace, MIT-licensed with their notices | the protocol crates under `crates/`, their entries in `Cargo.toml` and `deny.toml`, their release, the `LICENSE`, `NOTICE.md`, and `license` field of each, and `THIRD-PARTY-NOTICES.md` where it names them | ⚪ superseded by OPS-protocol-crates-here-unpublished |
| [OPS-trap-socket-passed-by-systemd](OPS-trap-socket-passed-by-systemd.md) | systemd binds the trap port and the node keeps that one socket | `packaging/imedge-traps.socket` and its installation, the capabilities of `packaging/imedge.service`, `activation.rs` of `imedge-adapter-systemd` and its crate `listenfd`, the socket of the trap receiver in `imedge-adapter-snmp`, the stop of the node in `packaging/imedge-rollback-php.sh`, and the second local change of `vendor/async-snmp` | ⚪ superseded by OPS-systemd-passes-one-trap-socket |
| [OPS-uncached-crate-check-on-instruction](OPS-uncached-crate-check-on-instruction.md) | A check that needs a crate no build of the workspace fetches runs on instruction, offline, and no table declares it | `scripts/check-outside-consumer.sh`, the comment of `nuc.toml` that names the project's scripts run on instruction, the table `Outside consumer self-test` of `nuc.toml`, and every check of this project that needs a crate no build of the workspace fetches | ⚪ superseded by OPS-uncached-crate-check-runs-offline |
