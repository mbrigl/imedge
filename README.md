# IMEdge Node (Rust)

[![Checks](https://github.com/mbrigl/imedge/actions/workflows/checks.yml/badge.svg)](https://github.com/mbrigl/imedge/actions/workflows/checks.yml)
[![Release](https://img.shields.io/github/v/release/mbrigl/imedge)](https://github.com/mbrigl/imedge/releases/latest)
[![License](https://img.shields.io/github/license/mbrigl/imedge)](LICENSE)

A rewrite of the [IMEdge](https://github.com/im-edge) node in Rust: one statically linked
program per host that collects measurements, inventory, status, and discovery results from network
devices and runs side by side with the PHP nodes it replaces. The work is driven by a written
**specification** ([`docs/SPECIFICATION.md`](docs/SPECIFICATION.md)), **Architecture Decision
Records** ([`docs/adr/`](docs/adr/)), and **plans** of tickets for coding agents under `docs/plan/`
while work is open; the migration plan `docs/plan/rust-migration/` closed on 2026-12-23 and stands
in the history.

> For agent instructions, see [`AGENTS.md`](AGENTS.md), the single source of truth for all coding
> agents.

> [!NOTE]
> **This project still carries its template setup.** The one-time steps that turn the scaffold
> into your own project are in [`TEMPLATE-SETUP.md`](TEMPLATE-SETUP.md); ask your agent to run the
> `setup-project` skill to be walked through them, one question at a time. Once you are through
> them, `.agents/skills/setup-project/setup.sh --close` removes that file and this note.

## Overview

IMEdge collects very large numbers of measurements from network devices at the edge of a network
and feeds them into the Icinga ecosystem. This project rebuilds its node in Rust with a hexagonal
structure, keeps every external interface of the PHP node behind compatibility adapters, and
migrates in tested vertical slices. It is for operators of IMEdge and for the developers and
coding agents who carry out the migration. The problem statement and goals live in
[`docs/SPECIFICATION.md`](docs/SPECIFICATION.md), the vocabulary in
[`docs/GLOSSARY.md`](docs/GLOSSARY.md), the analysis of the PHP node in
[`docs/reference/`](docs/reference/README.md).

## Prerequisites

- [VS Code](https://code.visualstudio.com/) with the
  [Dev Containers](https://marketplace.visualstudio.com/items?itemName=ms-vscode-remote.remote-containers)
  extension, or any DevContainer-compatible IDE
- Docker / Podman (rootless) available on the host
- Outside the Dev Container: bash 4.4 or later for the template's scripts and their self-tests
  ([NUC-checks-run-by-nuc §6](docs/adr/NUC-checks-run-by-nuc.md)), which macOS does not ship, and
  [`nuc`](https://github.com/hivevm/nuc-tools/releases) for the git hooks
  ([NUC-hooks-run-nuc](docs/adr/NUC-hooks-run-nuc.md))

## Getting Started

> Setting the project up for the first time? Create the repository from the template, with
> **Use this template** on GitHub or with
> `gh repo create <owner>/<name> --template hivevm/nuc --public --clone`. A private repository
> needs a paid GitHub plan for the rulesets of
> [Repository settings](CONTRIBUTING.md#repository-settings).
> The one-time steps are in [`TEMPLATE-SETUP.md`](TEMPLATE-SETUP.md), on a host other than GitHub
> with its section *Another host*; the close of the setup
> removes this paragraph with that file.

1. Open the repository in VS Code and choose **Reopen in Container**. The Dev Container and the
   preconfigured agent extensions build automatically, and the container enables the repository's
   git hooks with the merge settings they rely on ([Git hooks](CONTRIBUTING.md#git-hooks)). Working
   outside the container? Run the commands listed there yourself, once per clone.
2. Authenticate your coding agent inside the container (for Claude Code: `claude login`).
3. Start working with the agent. Drive the work from the specification and the ADRs.

## Build, Test & Run

The commands of [OPS-cargo-tests-name-all-failures](docs/adr/OPS-cargo-tests-name-all-failures.md),
with the toolchain that [`rust-toolchain.toml`](rust-toolchain.toml) pins through rustup.
[`scripts/check-build.sh`](scripts/check-build.sh) runs all of them, the dependency gates of
[SEC-no-system-libraries](docs/adr/SEC-no-system-libraries.md) and the static release builds
included, and `nuc gate` runs that script by its `[[check]]` table in [`nuc.toml`](nuc.toml).

- **Build:** `cargo build --workspace --locked`
- **Test:** `cargo test --workspace --locked --no-fail-fast`, which runs past a failing test
  binary, so that a red run names every failing test
- **Lint:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and
  `cargo deny check`
- **Run:** `cargo run -p imedge-node -- run --config <file>`; a configuration comes from
  `imedge init` or `imedge import-php`
- **Release binaries:** `cargo build --release --locked --target <arch>-unknown-linux-musl` with
  `-p imedge-node --bin imedge`, with `-p imedge-hub --bin imedge-hub`, and with
  `-p imedge-adapter-php-hub --bin imedge-shadow-compare`,
  `<arch>` being `x86_64` or `aarch64`, into `target/<arch>-unknown-linux-musl/release/`. The C
  code of ring needs a compiler for the target: `musl-gcc` (musl-tools) for x86_64, and
  `CC_aarch64_unknown_linux_musl=clang` for aarch64. No package carries the binaries:
  [Installing the node](#installing-the-node) puts them in place. CI builds both targets on every
  run, by `CHECK_BUILD_CI` of `scripts/check-build.sh`. A local run of the script, as
  `nuc gate` makes it, builds them only when a `Cargo.toml`, `Cargo.lock`, a
  `build.rs`, a file under `.cargo/`, `rust-toolchain.toml`, or the script changed since they last
  passed in the same target directory; otherwise it names the step it skipped
- **Roles extension:** a node certificate carries its roles in an extension whose object
  identifier lies at `.509.2` below a base that the build variable `IMEDGE_ROLES_OID_BASE` sets,
  such as `IMEDGE_ROLES_OID_BASE=1.3.6.1.4.1.<your enterprise number> cargo build ...`. Without
  it, the base is the test base `1.3.6.1.4.1.32473`, and the object identifier is
  `1.3.6.1.4.1.32473.509.2`. RFC 5612 reserves the enterprise number 32473 for documentation, so
  a build for production use must replace the test base with one of its own. Every node and hub
  of an installation must be built with the same base, since each reads the roles only under its
  own
- **Benchmark:** `scripts/bench-baseline.sh` measures the baseline of the PHP node, every figure of
  Q-1, inside the Dev Container: two runs back to back on one boot of the host, compared figure by
  figure, in about 3–4 hours and with about 930 GiB free under `/var/tmp`, or under the directory
  `--workdir <dir>` names.
  `--compare <report>` holds the last run against an earlier report of the same boot. With
  `--node hub` it measures the Rust hub's changes per second and its scale of 100 edge nodes
  instead, against a run of the PHP node's ingest alone (`--only ingest`), in about 10 minutes a
  run: about 20 minutes for the default two runs, about 10 with `--runs 1`. `--hub-store mysql`
  runs the hub in MySQL mode on a MariaDB of the run, with a hub built with the Cargo feature
  `mysql`, and `--hub-log-bin` turns the server's binary log on. It runs on
  instruction only: no `[[check]]` table of `nuc.toml` declares it
  ([OPS-baseline-benchmark-on-instruction](docs/adr/OPS-baseline-benchmark-on-instruction.md))
- **Outside consumer:** `scripts/check-outside-consumer.sh` builds `proto-tcp`, `proto-icmp`, and
  `proto-snmp` in a workspace outside this repository, by a git dependency on this clone at
  `HEAD` and with the patch entry of [`crates/proto-snmp/README.md`](crates/proto-snmp/README.md),
  runs the tests of `proto-icmp` and `proto-snmp` there, and holds that the workspace fails
  without the patch entry (G-13). It runs offline, in about 20 seconds, and needs the release of
  async-snmp 0.18.1 in Cargo's cache. Each run leaves a checkout of the commit, about 33 MB, in
  `$CARGO_HOME/git`, which Cargo's automatic gc should trim; on instruction only
- **Mutation testing:** `scripts/sensor-mutants.sh [<base> [<head>]]` runs cargo-mutants
  (`cargo install --locked cargo-mutants`) on the functions the commits from the merge base with
  `main`, or from `<base>`, changed, and lists the mutants that survive; on instruction only.
  [`mutants.yml`](.github/workflows/mutants.yml) runs it once a week on the commits of the past
  week, and over the whole workspace when started by hand with `-f scope=full`, and keeps its
  report

## Usage

The [operator manual](docs/manual/README.md) takes an operator from an empty host to a running
setup of each constellation, PHP and Rust compared on the way; the runbooks below are its
sources for each procedure.

The program `imedge` runs the node as the service `imedge`, configured by one TOML file,
`/etc/imedge/node.toml`. On a new host the operator writes that file with a new UUID,
`imedge init --output /etc/imedge/node.toml`. Where the configuration of a PHP node is present,
the operator imports it:

```console
$ imedge import-php --home /var/lib/imedge --output /etc/imedge/node.toml
$ systemctl start imedge
```

The import reads `node.json`, the enabled PHP features and their settings, the registered metric
stores, and `IMEDGE_SOCKET` of the unit's environment files. It refuses a field it has no place for.
Run as root, it refuses a directory on the way to a file it reads, or one it lists, that every user
may write to without the sticky bit, naming it and the `chmod`. It also refuses a directory above
`--home` that a user other than root owns, and one from `--home` down that a user other than root
and the owner of `--home` owns, naming it. A metric store it reads outside `--home` must lie in
directories of root's, even where `imedge` owns it. The program `imedge` runs the role edge alone;
the hub is the program `imedge-hub`. So the import refuses a PHP node with the inventory feature,
enabled or holding settings, whose database credentials belong to a hub, and `--role` with the role
hub or all-in-one; the switch of the hub, not built yet, is to import such a node.
`--output` writes a new file readable by the group `imedge` of the service; `--group` names another.
Whoever runs it, the command follows no link on the way to `--output` or to an `--env-file`, nor
in the file's place, and refuses there what is not a file. It refuses an environment file with a
second hard link, or of more than 1 MiB. Run as root, it refuses a directory on the way to either
that every user may write to without the sticky bit, or that a user owns other than root and the
owner of `--home`, from `--home` down; so `/etc/imedge` and `/etc/default` must be root's.
`imedge init --output`, run as root, trusts root and the service user `imedge` there, and refuses
where the user `imedge` or its group does not exist; `migrate-php` trusts the user of `--owner`.
`imedge run` reports readiness to systemd and stops on SIGTERM.

`rrd.graph` and `rrd.data` of the compat RPC, which Icinga Web 2 sends, carry an rrdtool command.
The node, and the hub for its own metric store of Icinga performance data, run it on the store's
files, and rrdtool reaches no rrdcached. The store has rrdcached write each file a `DEF` reads
first. A `DEF` must be `DEF:<vname>=<file>:<ds>:<CF>`, with the options `step=`, `start=`, `end=`,
and `reduce=` alone; another form, and a file whose name holds a `\`, is refused.

### Installing the node

No package installs the node. It runs on the distributions of the specification's constraints,
with systemd, on x86_64 and aarch64: RHEL, Alma Linux, and Rocky Linux 8 and 9, Debian 12,
Ubuntu 22.04 and 24.04, and SUSE Linux Enterprise and openSUSE Leap 15. The binaries are static,
so only the installation differs between them. The edge node and the hub are released apart, as
archives for each architecture
([OPS-node-and-hub-released-apart](docs/adr/OPS-node-and-hub-released-apart.md); the
[operator manual](docs/manual/README.md) and its [quick start](docs/manual/quick-start.md) say
which archive goes where). As root on the host, in the unpacked archive
`imedge-node-<version>-<arch>`, the operator runs [`packaging/install.sh`](packaging/install.sh):

```console
# packaging/install.sh --release bin
```

In a copy of this repository, with the two release binaries of
[Build, Test & Run](#build-test--run) built for the host's architecture, `packaging/install.sh`
without `--release` takes them from `target/<arch>-unknown-linux-musl/release`.

On RHEL, Alma Linux, and Rocky Linux it refuses a host where the PHP node's package
`imedge-node` is installed, whose files have the same paths; the switch removes that package
first. With `--hub`, from a hub archive, it installs the hub alone on every host: `rrdtool`, the
licence, the hub of `--hub` below, and the group of `--web-user`. It writes no file of the edge
node and needs no release binary but `imedge-hub`. On the PHP hub's host it so leaves the PHP
node's user, home, program, service, and tmpfiles entry as its package installed them, as
[Shadow operation of the hub](#shadow-operation-of-the-hub) needs, and says so. A host that runs
the hub and an edge node installs each from its own archive. Once the package is removed,
`packaging/install.sh` installs the edge node there too.
It installs, and its header says each step:

- `rrdtool` and `rrdcached` of the system, which the node runs for its metric stores:
  - RHEL, Alma Linux, Rocky Linux: `dnf install rrdtool`;
  - Debian, Ubuntu: `apt-get install rrdtool rrdcached`; that package enables a system-wide
    `rrdcached` service the node does not use, and `systemctl disable --now rrdcached` stops it;
  - SUSE Linux Enterprise, openSUSE Leap: `zypper install rrdtool rrdtool-cached`;
- the service user `imedge`, its group, and its home `/var/lib/imedge`, on a new host; a host of a
  PHP node has them, and they stay as they are; a group `imedge` without the user gets the user,
  and the user without the group gets the group; in the home, the directory `pki` of `imedge`,
  mode 0750, where it does not exist yet, into which the node renews its certificate of the hub
  link;
- the directory `/etc/imedge`, and the program `/usr/bin/imedge`;
- with the programs, on every distribution, the repository's MIT [`LICENSE`](LICENSE) and its
  [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md), as the MIT License asks of a copy of the
  work, in `/usr/share/doc/imedge`: Debian and Ubuntu keep a program's licence there, RHEL and SUSE
  under `/usr/share/licenses`, which Debian and Ubuntu do not use, while all of them keep a
  program's documents under `/usr/share/doc`; from a release archive also its `licenses/`, the
  licences of the crates its programs link, in `/usr/share/doc/imedge/node`, or with `--hub` in
  `/usr/share/doc/imedge/hub`;
- on RHEL, Alma Linux, and Rocky Linux alone, the comparison of the shadow operation
  `/usr/bin/imedge-shadow-compare` and the rollback `/usr/sbin/imedge-rollback-php`: the switch
  from a PHP node, its rollback, and the comparison run there alone, where the PHP node's packages
  exist;
- the service `imedge`, `/usr/lib/systemd/system/imedge.service`, and the tmpfiles entry of its
  socket directory `/run/imedge`, `/usr/lib/tmpfiles.d/imedge.conf`, which it creates;
- where `net.ipv4.ping_group_range` leaves the group `imedge` out, the file
  `/etc/sysctl.d/60-imedge-ping.conf`, which admits it, applied at once (see ICMP below);
- with `--hub`, in place of every item above but `rrdtool` and the licence, the hub alone: its
  service user `imedge-hub`, its group, and its home `/var/lib/imedge-hub` with mode 0700;
  `/etc/imedge-hub`, mode 0750, of root and the group `imedge-hub`; the program
  `/usr/bin/imedge-hub` of the archive, `imedge-hub` for the SQLite mode alone or
  `imedge-hub-mysql` for both modes (in a copy of the repository the build with the Cargo feature
  `mysql`, `target/mysql/<arch>-unknown-linux-musl/release/imedge-hub` of
  `scripts/check-build.sh`, copied beside the other release binaries); the service
  `imedge-hub.service`, which runs it as `imedge-hub` with the state directory
  `/var/lib/imedge-hub`; the tmpfiles entry of its admin socket's directory `/run/imedge-hub`;
  and the comparison of the shadow operation, `imedge-hub-compare.service` with its daily timer
  `imedge-hub-compare.timer`. It enables none of them and ships no `imedge-hub.socket`, so the
  hub serves no `/run/imedge/node.sock`
  ([Shadow operation of the hub](#shadow-operation-of-the-hub)).

The build script in CI runs the script in a container of each distribution, on x86_64, and checks
the unit, the tmpfiles entry, the directory `pki`, the ICMP range, `imedge --version`,
`imedge init` as the service user, the licence, and the hub of `--hub`, which it starts as
`imedge-hub` ([`scripts/check-install.sh`](scripts/check-install.sh)); SUSE Linux Enterprise is
covered by openSUSE Leap, and RHEL by Alma Linux.

The unit and the tmpfiles entry go under `/usr/lib` on every distribution. systemd reads both
directories on each of them, and `/usr/lib` is where the PHP node's package `imedge-node` puts the
same files. The program, the service, and the tmpfiles entry carry that package's names and paths,
so the two never share a host: the PHP node's package goes first. The same paths keep the link of
`systemctl enable` valid for either node, and in a rollback the PHP node's package replaces these
files in place, as rpm replaces a file no package owns; a unit of the Rust node under `/etc` would
hide the PHP node's after a rollback. `/etc` stays the operator's: `systemctl edit imedge` writes
a drop-in there, which outlives a new installation.

The unit hardens the service: `NoNewPrivileges=yes`, so neither the node nor the `rrdcached` and
`rrdtool` it starts gain a privilege by running a program; `ProtectSystem=full`, so `/usr`,
`/boot`, and `/etc` are read-only to them; and `PrivateTmp=yes`. The node writes its state store,
`pki`, socket, and metric stores, by default below `/var/lib/imedge` and `/run/imedge`; a path of
the configuration below `/usr` or `/etc` is read-only to it. The unit sets no
`ProtectSystem=strict` and no `ProtectHome=`, since a metric store lies wherever the operator puts
it.

**ICMP.** The ICMP collector opens an unprivileged ICMP socket, which the kernel grants to the
groups of `net.ipv4.ping_group_range`, so the unit grants no capability. The range differs by
distribution; `sysctl net.ipv4.ping_group_range` shows it:

- RHEL, Alma Linux, and Rocky Linux 9: `0 2147483647` from systemd's `50-default.conf`, which
  admits every group;
- RHEL, Alma Linux, and Rocky Linux 8: their systemd ships the same setting in later minor
  releases; the range may be empty before;
- openSUSE Leap 15 and SUSE Linux Enterprise 15: `0 2147483647` from `aaa_base`;
- Debian 12, Ubuntu 22.04 and 24.04: the kernel's empty range `1 0`, whose systemd ships no such
  setting.

Where the range leaves the group's id (`getent group imedge`) out, `install.sh` writes
`/etc/sysctl.d/60-imedge-ping.conf` and applies it with `sysctl -p`. The file holds the group's
id alone where the range is empty, and otherwise the one range that covers the old range and the
id, since the setting is a single range: it never narrows a range, and the groups between the old
range and the id are admitted too. A file of `/etc/sysctl.d` that sorts after it and sets the
range again wins at the next boot.

An operator who wants the raw socket instead grants the capability with `systemctl edit imedge`:

```ini
[Service]
AmbientCapabilities=CAP_NET_RAW
```

The node then holds `CAP_NET_RAW`, and so does each `rrdcached` and `rrdtool` it starts, since
ambient capabilities pass to the programs a process runs. With it, they may read every ICMP packet
the host receives and send any ICMP packet; the unprivileged socket sends echo requests alone and
sees only their replies. The sysctl file may then go.

**Traps.** An edge node listens for the SNMP traps and informs of its targets where its
configuration holds the section `[traps]`, and keeps the most recent of each target, 1,000 by
default and none older than 72 hours. Port 162 comes from the socket unit `imedge-traps.socket`,
which the installation puts beside the service and leaves disabled. systemd binds the port and
passes it to the node, so the service needs neither a capability nor a redirect of the firewall
([OPS-trap-socket-passed-by-systemd](docs/adr/OPS-trap-socket-passed-by-systemd.md)):

```toml
[traps]
listen = "[::]:1162"
per-target = 1000
```

```sh
systemctl enable --now imedge-traps.socket
systemctl restart imedge
```

The node binds `listen` only where systemd passes it no socket, such as when it runs outside the
unit. It logs `listening for traps on <address> from systemd` where it took the socket. The
operator moves the port by `systemctl edit imedge-traps.socket`:

```ini
[Socket]
ListenDatagram=
ListenDatagram=0.0.0.0:1162
```

While the socket unit listens, a trap on its port starts the node again. So the operator stops
the node with the socket unit first, `systemctl stop imedge-traps.socket imedge`, and starts both
again with `systemctl start imedge-traps.socket imedge`; a plain `systemctl stop imedge` lasts
only until the next trap.

It takes a trap only from the address of one of its targets and with that target's credential.
It drops the rest, counts them by reason, and logs the counts. A trap takes at most about 4 KiB
of text, so the 500,000 traps the node keeps of all targets together take at most about 2 to 3
GiB of the state store. Without `[traps]` the node receives none, but still drops
the traps an earlier configuration kept once they are older than 72 hours.

The Rust hub the node follows reads its traps over the hub link, keeps each once, and lists them
newest first to the tenant of their target at `GET /api/v1/traps?target=<uuid>`; a list without
`target` is refused with 422. Where its `[icinga.api]` names the Icinga API, it also sends each
trap to Icinga 2 as a WARNING of the passive service `SNMP Traps` of the host whose name is the
target's UUID; the last line of the output, `Trap <node uuid>/<position>`, identifies the trap,
and a trap may arrive twice after the hub stopped while sending it. In the trap's texts the hub
writes each control character, line separator, format character of bidirectional text
(`Bidi_Control`), backslash, `<`, `>`, and `&` as `\xNN` or `\uNNNN` (see
[Traps sent to Icinga](docs/ARCHITECTURE.md#traps-sent-to-icinga)). The hub creates nothing in
Icinga 2: define the service on the hosts that are to show traps, for example with an apply rule,
and give the API user the permission `actions/process-check-result`:

```
apply Service "SNMP Traps" {
  check_command = "dummy"
  enable_active_checks = false
  enable_passive_checks = true
  max_check_attempts = 1
  volatile = true
  vars.dummy_state = 0
  vars.dummy_text = "No trap since the last check"
  assign where match("*-*-*-*-*", host.name)
}
```

A trap of a host without the service is refused by Icinga with 404: the hub logs the refusal,
counts it, keeps the trap, and goes on with the next one. While the API cannot be reached, the hub
tries the same trap again, up to every 30 seconds, and reads no further trap of that node; the
node keeps them meanwhile within its bounds.

### Enrolling a node at the Rust hub

A node takes its certificate of the Rust hub's CA with a one-time token, without copying a key
or a certificate by hand
([SEC-tokens-name-node-until-switch](docs/adr/SEC-tokens-name-node-until-switch.md)). On the
hub, which must listen with `[hub-link] listen`, the operator issues a token for the node's tenant
(its UUID or `default`) and roles, bound to the node's UUID with `--node`. A token without a node
UUID enrolls a node the hub does not know yet, but never one it knows. Before the switch, a PHP hub
may hold nodes this hub does not know, so the hub refuses a token without `--node`, in SQLite mode
and in MySQL mode, naming the rule, and issues nothing. It issues one only while its configuration
holds the mark of the switch, `switched = true` in `[hub]`, which it reads at its start. The switch
writes the mark in either mode, and the import that ends the MySQL mode writes it
(`--ends-mysql-mode`); the configuration that the switch keeps for a rollback lacks it. A new
installation without a PHP hub sets it by hand; set it nowhere else, since a mark set during
shadow operation lets a token take over a node of the PHP mesh at this hub. The token carries the
fingerprint of the hub's CA and the hub's node UUID. It is shown once and expires after 24 hours
unless `--expires` names another lifetime, such as `12h`, 7 days at most:

```console
$ imedge-hub enrollment issue --tenant default --roles peer,control --node <node UUID>
$ imedge-hub enrollment list
$ imedge-hub enrollment revoke <id>
```

On the node, as root, the command reads the token from standard input, so it stays out of the
shell's history and the process list:

```console
$ imedge enroll --address <hub>:<port> < token
```

The node makes a new key and trusts only the hub of the token's UUID with a certificate of the CA of
the token's fingerprint, so another node of that CA cannot play the hub and learn the token. It
writes its key, its certificate, and the CA certificate where `[hub-link]` names them, or into
`/var/lib/imedge/pki` (`--pki`), adding the section `[hub-link]` with the hub's address and UUID
where the configuration has none. Run as root, it gives the pending key, the key, the certificates,
and the directories of the key and the certificate where it made them, or where it found one
missing and then opened one of root's that is empty, to the service user `imedge`, which renews
them. Before it sends the token, it refuses where that user or its group
does not exist, where `imedge` cannot enter a directory on the way, and where a directory of the
key or the certificate exists and `imedge` cannot write to it, naming the `chown` that fixes it.
Run as root, it also refuses a directory on the way or of the key or the certificate that every
user may write to without the sticky bit, naming it and the `chmod o-w` or `chmod +t` that fixes
it. It also refuses a directory there that a user other than root and `imedge` owns, such as
`/home/alice/pki`, naming it: name another path, or give a directory that serves the node alone to
`imedge`.
It also refuses a symbolic link on the way to those directories, run as root or not, such as a
`/var/lib/imedge` linked to another disk, since `imedge` could swap such a link while root
writes there: name the real path with `--pki`, or in `[hub-link]`. Its certificates of
the PHP hub's CA under `[mesh]` stay as they are, and it refuses `[hub-link]` files that are those
of `[mesh]`. It reads the configuration (`--config`) through the same walk before it sends the
token, and adds `[hub-link]` through it, keeping the file's owner, group, and permission bits, so a
`node.toml` of mode 0640 and the group `imedge` stays readable to the service. Where `--config`
names a link, it refuses, naming it: name the file the link leads to. It also refuses a `..` in
`--config`, a file with a second hard link, and one of more than 1 MiB. Run as root, it refuses a
directory on the way to the configuration that every user may write to without the sticky bit, or
that a user other than root and `imedge` owns. `imedge csr`, `certificate`, and `trust`, with or
without `--hub-link`, and `imedge rpc` without `--socket` read `--config` the same way: they refuse
a link, a `..`, a file with a second hard link, and one of more than 1 MiB. Run as root, `rpc` and
the three with `--hub-link` also refuse where the user `imedge` does not exist; the three without
`--hub-link` refuse to run as root at all, naming `runuser -u imedge`. A token works once. Until
the certificate is written, the new key waits in
`<key>.pending`; when a run fails after the hub used the token, such as when its answer is lost, run
the same command with the same token again: it sends the pending key, and the hub answers with the
same certificate. A source that draws 10 refusals within a minute, or leaves 10 connections without
a request, is refused for the rest of it, and holds at most two enrollments at once. Several nodes
behind one address, such as a NAT, that enroll at once see the third connection dropped; the command
then says that it is safe to run it again with the same token, and a later run succeeds.

A linked node renews its certificate of the hub's CA itself, over its hub link
([API-hub-link-protocol](docs/adr/API-hub-link-protocol.md)): once two thirds of its
validity have passed, it makes a new key, and the hub issues the certificate with the node's UUID
and the roles of its current one. The new key waits as `<key>.pending` until the node keeps a
certificate of it. The node writes the key and the certificate where `[hub-link]` names them, so the
user `imedge` must be able to replace them, then ends its hub link once and links again at once with
them. A failed renewal keeps the current files and is tried again with the same key 15 minutes later
on the same link, or on the next link; where the hub had issued already, as after a lost answer, it
sends the same certificate again on either, and issues nothing. The hub issues a new certificate
only for the certificate it issued last for the node, and at most once per link. The certificate
that one replaced receives nothing new: it receives the latest certificate again, and only for a
request of the latest one's key. A certificate `imedge-hub ca sign` signs for a node's UUID replaces
that record, so the node's certificate of the hub link then cannot renew. `imedge-hub backup` copies
the record, `issued/` of the state directory, which holds no key; a restore puts it back beside
`ca.fingerprint`, owned by the hub's user `imedge-hub`, the directory of mode 0700 and its files of
mode 0600, or each node must enroll again. A hub restored from a backup older than a node's last
renewal refuses that node for good, and it must enroll again. A node the hub refuses for good logs
once that it must enroll again, and asks no more. A node whose hub does not renew over the link
warns once per link while its renewal is due. A node whose certificate expired while it was not
linked logs that it must enroll again. For either, issue a new token that names it, run
`imedge enroll` again, and restart the node (`systemctl restart imedge`), which reads the files of
`[hub-link]` at its start.

### Following the Rust hub and accepting it

An edge node in shadow operation links to the PHP hub over `[mesh.peers]` and to the Rust hub
over `[hub-link]`, and follows one of them
([API-hub-link-protocol §17](docs/adr/API-hub-link-protocol.md)): it takes the
targets and credentials of that hub alone, and refuses the other hub's calls that change a metric
store or send a credential. Both hubs read its change stream, each from its own position. Without
`followed-hub` in `[node]`, the node follows the PHP hub while `[mesh.peers]` names one. The switch
names the Rust hub on each edge host:

```console
$ imedge hub follow <Rust hub UUID>
$ imedge hub follow <PHP hub UUID>    # back to the PHP hub
```

The command writes `followed-hub` into `[node]` of the configuration (`--config`,
`/etc/imedge/node.toml` by default) and changes no other line, so comments and layout stay; it
replaces the file atomically with its owner, group, and permission bits; a setuid, setgid, or
sticky bit of the old file is dropped. It reads and writes the
file through a walk that follows no link on the way or in the file's place, whoever runs it: where
`--config` names a link, it refuses before it reads the file, naming it, and the operator names
the file the link leads to. It also refuses a file with a second hard link, or of more than
1 MiB. Run as root, it also refuses a directory on the way that every user may
write to without the sticky bit, or that a user other than root and `imedge` owns, naming it. A
running node takes the change at
once, on its local socket: it ends its link to the hub it starts or stops following, and that hub
sends its assignment, or the PHP hub its targets and credentials, on the new link. A stopped node
takes it at its start. No entry of the change stream is lost. Before it names the PHP hub, the
command compares the node's oldest kept position with the position the PHP hub stored, from the
running node or from the state store of a stopped one; where an entry above the PHP hub's position
is gone, it refuses, names both positions, and changes nothing. The PHP hub would miss that
entry; follow the Rust hub, or migrate the node again. A node whose file names the PHP hub so
starts anyway, since polling goes on, and logs an error naming both positions;
`node.getHubSettings` then shows `phpHubMisses` as true.

The command runs as root or as the node's user: of the members of the socket's group, only they
have the running node take the setting. The running node takes `followed-hub` and `accepted-hub`
alone; a hub of a changed `[hub-link]` or `[mesh.peers]` waits for the next start, and the command
refuses to name it before. Where the node refuses, the command puts the old file back. Where the
node's answer is lost, run the command again: the node may have taken the setting, and the second
run writes the file and has the node take it once more, so that both agree. A node that runs a
program from before these commands does not know them; restart it with the new program first.

Once the Rust hub serves every node, the operator accepts it
([API-hub-link-protocol §18](docs/adr/API-hub-link-protocol.md)):

```console
$ imedge hub accept
```

The command records `accepted-hub` in `[node]` the same way, and refuses, changing nothing, while
the node follows the PHP hub. The node then leaves out the PHP-hub adapter: a running node ends
its peer links to the PHP mesh and opens none again, and drops the PHP hub's floor of its change
stream, which the PHP hub no longer reads; at each later start, it opens no peer link and says so
in its log. `[mesh]` may stay in the file. A node with the acceptance follows the Rust hub alone;
`imedge hub follow` refuses the PHP hub, and a running node takes an acceptance removed from the
file only at its next start. `imedge rpc --command node.getHubSettings` shows the followed hub, the
accepted one, and both positions.

### Importing a PHP hub's database

A hub in SQLite mode takes over the inventory of a PHP hub by one import of its database
([DAT-central-store-own-schema](docs/adr/DAT-central-store-own-schema.md)), before its first
start, while the PHP hub, or a Rust hub in MySQL mode, may go on writing it. The program needs
the Cargo feature `mysql`; a build without it refuses, naming it. The file names the database as
`[store.mysql]` of a hub in MySQL mode does; the configuration is the hub's in SQLite mode. The
import names its use by one of three options: `--php-store <UUID>` or `--no-php-store` in shadow
operation, as below, or `--ends-mysql-mode` at the end of the MySQL mode. Without one of them, or
with `--no-php-store` beside another, it refuses, naming the options, before it reads or writes
anything:

```console
$ imedge-hub import /etc/imedge-hub/php-hub.toml --php-store <UUID> \
    --config /etc/imedge-hub/hub.toml
```

The import reads the database on one consistent snapshot and changes nothing in it. It writes
into the hub's state directory whole or not at all, and refuses a database that holds inventory
already, before it reads the source; the row the hub wrote for itself at a first start counts
as none. Each node continues its change stream at the position the snapshot holds. It refuses
what the hub's store cannot keep, such as two names of one tenant differing only in case, and
prints why. A node of the source named as the hub under another UUID is refused, since the hub
records itself under its name: where that node is the PHP hub, give the Rust hub its UUID in
`[node] uuid`, otherwise rename one of them. Conflicting rows of the country ranges are fixed in
the source database, not in Icinga Web 2. The import prints what it keeps otherwise as lines
`reported:`, such as references of a tenant's object to one of the default tenant, references
across tenants, objects of a deleted tenant, exact copies of a country range left out, and
passphrases of fewer than 8 or more than 64 octets, naming no secret. The RRD files of the hub's
own metric store, `[icinga] store_uuid`, are recorded with their tenant; move the store's
directory yourself.

In shadow operation, name the PHP hub's own metric store of Icinga performance data with
`--php-store`, the `uuid` of its `.icinga-metrics/metric-store.json`, as `PHP_STORE` of the
comparison names it. The import then leaves that store's RRD files out and reports their count.
The Rust hub writes its own files from Icinga, and no node's change stream holds the PHP hub's.
The database does not tell that store from an edge node's, so the import cannot find it alone:
where it took no option, it would record the store's files under the edge node whose target names
their host. It refuses a store of which the database holds no file, and the hub's own store,
naming the store, and writes nothing then. Where the PHP hub has no metric store of its own, say
so with `--no-php-store` instead; the import then keeps every file of the database:

```console
$ imedge-hub import /etc/imedge-hub/php-hub.toml --no-php-store \
    --config /etc/imedge-hub/hub.toml
```

The switch needs no option: it names the PHP hub's store as the hub's own before its own import,
which keeps the files.

The import that ends the MySQL mode
([DAT-mysql-mode-ends-with-rest §10](docs/adr/DAT-mysql-mode-ends-with-rest.md)) reads the
configuration of the hub in MySQL mode as its source, and writes the mark of the switch,
`[hub] switched = true`, into the configuration of the hub in SQLite mode, so that the hub issues
an enrollment token without `--node`
([SEC-tokens-name-node-until-switch §10](docs/adr/SEC-tokens-name-node-until-switch.md)):

```console
$ imedge-hub import /etc/imedge-hub/hub-mysql.toml --ends-mysql-mode \
    --config /etc/imedge-hub/hub.toml
```

It leaves the configuration in MySQL mode unchanged, for a rollback to that mode. With the option,
the import refuses a source without `[store] backend = "mysql"`, and one without the mark of the
switch, which the switch in MySQL mode writes into that configuration: the configuration of a
shadow operation lacks it, and its PHP hub may still hold nodes the Rust hub does not know. It
refuses `--php-store` and `--no-php-store` beside the option. Any other import writes no mark.
The secrets are sealed with the key of the credentials, `keys/credential.key` of the state
directory, which the import creates where it is missing.

### Shadow operation of the hub

The Rust hub runs beside the PHP hub, fed by the same Rust edge nodes, and a daily comparison holds
the two against each other (spec, *Shadow operation*). The PHP hub stays the production hub: it
alone writes to the Icinga API, receives the traps, and serves `/run/imedge/node.sock`, and Icinga
Web 2 writes the configuration into its database alone. The Rust hub in shadow operation:

- writes a database of its own: in MySQL mode a copy of the PHP hub's, of the same schema; in
  SQLite mode its own store from the [import](#importing-a-php-hubs-database);
- names no `[hub] socket`, and its `imedge-hub.socket` stays disabled
  ([API-mysql-hub-serves-local-socket §4, §7](docs/adr/API-mysql-hub-serves-local-socket.md));
- names no `[icinga.api]`, so it writes nothing to Icinga, and asks for no trap stream, which an
  edge node offers only to the hub it follows
  ([API-hub-link-protocol §8](docs/adr/API-hub-link-protocol.md));
- in SQLite mode, reads with `[icinga] spool_directory` a copy of the performance data spool,
  never the PHP hub's, and writes its own RRD files below `/var/lib/imedge-hub`. A hub in MySQL
  mode has no Icinga ingest
  ([specification, *Constraints*](docs/SPECIFICATION.md#constraints)).

**Set up.** As root on the hub host, after `packaging/install.sh --hub`, which installs the hub
alone beside the PHP hub there, the PHP node's files untouched
([Installing the node](#installing-the-node)):

1. Edge nodes: each Rust edge node keeps `[mesh.peers]` of the PHP hub and follows it, which it
   does without `followed-hub`, or after `imedge hub follow <PHP hub UUID>`
   ([Following the Rust hub](#following-the-rust-hub-and-accepting-it)).
2. The Rust hub's database, while the PHP hub runs on:
   - MySQL mode: copy the PHP hub's database from one consistent snapshot into a database of its
     own, on the same server or another, readable and writable by the Rust hub's database user:
     ```console
     # mariadb -e 'CREATE DATABASE imedge_shadow CHARACTER SET utf8mb4 COLLATE utf8mb4_bin'
     # mariadb-dump --single-transaction imedge | mariadb imedge_shadow
     ```
   - SQLite mode: import the PHP hub's database with `--php-store <UUID>`, or with
     `--no-php-store` where the PHP hub has no metric store of its own, as
     [Importing a PHP hub's database](#importing-a-php-hubs-database) says.
3. `/etc/imedge-hub/hub.toml`, mode 0640 of root and the group `imedge-hub`: the Rust hub's own
   `[node] uuid`, not the PHP hub's; `[hub-link] listen`; in MySQL mode `[store]` with
   `backend = "mysql"` and `[store.mysql]` naming `imedge_shadow`; in SQLite mode, where Icinga's
   performance data is compared, `[icinga] spool_directory` of a second perfdata writer of
   Icinga 2 that fills a directory of its own, such as `/var/spool/icinga2/perfdata-shadow`. No
   `[hub] socket`, no `[icinga.api]`.
4. `/etc/imedge-hub/php.toml`, mode 0640 of root and the group `imedge-hub`, whose
   `[store.mysql]` names the PHP hub's database, with a user that may read it; `SELECT` is
   enough, and the comparison reads on one snapshot of a read-only transaction. And
   `/etc/imedge-hub/compare.env`, of the same owner and mode, which names the PHP hub's own metric
   store of Icinga performance data, the `uuid` of its `.icinga-metrics/metric-store.json`:
   ```sh
   PHP_STORE=<UUID of the PHP hub's metric store>
   COMPARE_OPTIONS=
   ```
   The PHP hub writes that store's files into its database, as no node's stream does; the
   database does not tell them from a node's, so the comparison needs the UUID to leave them out
   of the rows, and the daily run fails without the file.
5. MySQL mode: wait one minute after the copy. The copy holds the PHP hub's record in the table
   of instances, which nobody refreshes there; a minute on it is stale, and the Rust hub removes
   it at its start
   ([DAT-mysql-mode-ends-with-rest §6](docs/adr/DAT-mysql-mode-ends-with-rest.md)). Earlier,
   the hub refuses to start, naming the record.
6. Start the hub and its daily comparison:
   ```console
   # systemctl enable --now imedge-hub.service imedge-hub-compare.timer
   ```
7. Link each edge node to the Rust hub: issue an enrollment token for the node
   ([Enrolling a node](#enrolling-a-node-at-the-rust-hub)), run `imedge enroll` on the edge host,
   and restart its node, which takes the new `[hub-link]` at its start. It goes on following the
   PHP hub: it applies the PHP hub's assignment alone, compares the Rust hub's and logs and
   acknowledges each difference, and refuses the Rust hub's calls that change a metric store or
   send a credential. Each hub reads its change stream from its own position.

**Check.**

- `imedge-hub stream <node UUID>` shows the Rust hub's position in each node's stream, without an
  error; `imedge rpc --command node.getHubSettings` on an edge host shows the PHP hub as followed
  and both positions.
- The comparison runs once a day as `imedge-hub` (`systemctl list-timers imedge-hub-compare.timer`)
  and keeps each report, `compare-<UTC time>.md` and `.json`, in `/var/lib/imedge-hub/reports`. It
  compares the two databases entity by entity, grouped by target, table, and column. A run with
  a difference of G-4 fails, which `systemctl --failed` shows. A target or a credential written
  into the PHP hub's database after the copy or the import is listed apart, as *Configuration
  drift*, and fails no run. Run it at once with `systemctl start imedge-hub-compare.service`, or
  by hand:
  ```console
  # runuser -u imedge-hub -- imedge-hub compare --php-store <UUID> /etc/imedge-hub/php.toml
  ```
  Run as root, the comparison is refused: its rrdtool asks the hub's rrdcached to flush the files
  it reads, on a socket that `imedge-hub` controls.
  The rows are compared exactly. A note of the report names a metric store whose files the PHP
  hub alone holds, which may be its own store under another UUID than `PHP_STORE`. With `--rrd`
  the run fails where `PHP_STORE` is not the `uuid` of `.icinga-metrics/metric-store.json` in
  that directory. Without `--rrd` a wrong `PHP_STORE` is not detected: the rows of that store's
  files are left out on both sides, which hides each difference among them, so take the UUID
  from that file of the PHP hub's Icinga store directory. In SQLite mode the rows the
  PHP hub holds alone that the import leaves out, by the import's own rule, are listed apart, as
  *Rows the import leaves out*, and fail no run.
  Each hub writes the rows of a node's entries and the node's position in one transaction, and
  the report names both positions of each node. While one hub has written an entry of a node
  that the other has not yet, the two stand at different positions of its stream: the comparison
  reads both again, every 10 s for up to 5 minutes (`--catch-up`), and takes the rows of that
  node from a read at which its positions agreed; a note names the node. A node still at
  different positions then is a difference, and so are its rows. At the same position both
  hubs hold the rows of the same entries, unless the PHP hub writes old entries anew, as it does
  after a node's row is created again while its Redis keeps the node's stream.
- Edge nodes linked to the PHP hub alone, such as those not yet enrolled at the Rust hub, show
  each row the PHP hub wrote for their targets since the copy as a difference. Until every edge
  node is linked to both hubs, name those that are with `--node <UUID>`, repeated, in
  `COMPARE_OPTIONS`; the comparison then holds them and the rows of their targets alone, and its
  report counts the rows of other targets it left out. A node neither hub knows fails the run.
- RRD files of Icinga performance data, SQLite mode: with `COMPARE_OPTIONS="--rrd <directory of the
  PHP hub's metric store>"`, the directory that holds `rrdcached/data`, the comparison also holds
  that store's files against the Rust hub's own over the last day (`--period`), within a relative
  tolerance of 1 % (`--relative`, `--absolute`). The user `imedge-hub` must read the PHP hub's files
  and the store's `.icinga-metrics/metric-store.json`; it gets no access to the PHP hub's rrdcached
  socket, which would let it write them, and the comparison never speaks to that rrdcached. An
  rrdcached holds values for a while before it writes them: the comparison has the Rust hub's own
  flush each of its files, and compares each pair up to the end of the period less a settle window
  of 2 hours (`--settle-window`). The window must exceed the PHP hub's rrdcached's `-w` plus `-z`,
  which its command line shows, plus the longest check interval of a host. A pair of which one file
  was last updated before that window and the other within it is a difference, `(last update)`,
  since one file stopped; a note counts the pairs whose period lies within the window.
- The PHP node still answers on `/run/imedge/node.sock`, and `systemctl is-enabled
  imedge-hub.socket` says it is not enabled.

**Take the copy or the import again**, such as after much drift or after a change of the PHP hub's
configuration that the Rust hub should hold:

1. `systemctl stop imedge-hub.service`.
2. MySQL mode: drop `imedge_shadow`, copy it again as in step 2 of *Set up*, and wait a minute.
   SQLite mode: move the hub's store aside, `inventory.db` with its `-wal` and `-shm` files in
   `/var/lib/imedge-hub`, and import again with the same `--php-store <UUID>` or
   `--no-php-store`; the state directory keeps the hub's CA, so the edge
   nodes need no new certificate.
3. `systemctl start imedge-hub.service`. Each edge node's stream continues at the position the
   copy or the import holds; the node still keeps those entries for the PHP hub.

**Stop the shadow operation:**

1. `systemctl disable --now imedge-hub-compare.timer imedge-hub.service`.
2. On each edge host, remove `[hub-link]` from `/etc/imedge/node.toml` and restart the node; it
   keeps following the PHP hub.
3. MySQL mode: drop `imedge_shadow`. The reports stay in `/var/lib/imedge-hub/reports`.

`crates/imedge-contract-tests/shadow-hub.py` follows this runbook in the Dev Container against the
PHP hub of `php-mesh.py`, for MySQL mode.

### Switching the hub

The switch makes the Rust hub the production hub in one maintenance window, and a rollback takes
the PHP hub back until the operator accepts the Rust hub. The command `imedge-hub switch` runs on
the hub host and reaches no edge host
([API-hub-link-protocol §17](docs/adr/API-hub-link-protocol.md)); the runbook
runs `imedge hub follow` on each edge host.

**Before.** Every edge node runs Rust, holds a certificate of the hub's CA, and is linked to the
Rust hub in [shadow operation](#shadow-operation-of-the-hub); the comparison of the last days
shows no difference. In MySQL mode, grant the Rust hub's database user on the PHP hub's database
the rights it holds on the copy: the switch keeps `user` and `password_file` of `[store.mysql]`
and takes the server and the database from `php.toml`, and checks that this user reads the PHP
hub's database before it stops anything. The web server's user is a member of `imedge-web`
(`packaging/install.sh --web-user`).

**Switch**, as root on the hub host:

```console
# imedge-hub switch /etc/imedge-hub/php.toml
```

In this order, the command:

1. refuses, changing nothing, where `hub.toml` holds the mark of the switch already, or where
   another hub instance writes the PHP hub's database: a fresh record of a Rust hub, or two fresh
   records, in the table of instances;
2. stops the PHP hub (`systemctl disable --now imedge`, which also keeps it from starting at the
   next boot) and waits up to 75 s until its record is stopped or stale and none of the PHP
   node's listeners, the keys of `listeners` in its `node.json` and each `--php-listener`, accepts
   a connection; where it cannot stop it, or the record stays fresh, or a listener still accepts,
   it starts the PHP hub again (`systemctl enable --now imedge`) and refuses, so that nothing
   changed;
3. SQLite mode: imports the PHP hub's database, as
   [Importing a PHP hub's database](#importing-a-php-hubs-database) does, into a new database
   file, now that the PHP hub's last positions and Icinga Web 2's last writes are in it; where the
   import refuses, it starts the PHP hub again and leaves the shadow hub as it was;
4. copies the PHP hub's CA certificate and the certificates it signed, from
   `/var/lib/imedge/.imedge/CA`, into `php-ca/` of the state directory, for the overview of
   `imedge-hub certificates`; never its key;
5. stops the shadow hub, and checks again that the PHP hub has stopped, as in step 2 but without
   waiting, since a worker of it may have escaped the stop; where it runs again, the command says
   so, removes the imported database, and starts the PHP hub and the shadow hub again; SQLite
   mode: moves the shadow hub's `inventory.db` with its `-wal` and `-shm` files into
   `shadow-<date and time>/` of the state directory and puts the imported ones in place, keeping
   the token file `api-tokens`, the credentials' key, and `ca.fingerprint`;
6. keeps the shadow operation's `hub.toml` as `hub.toml.shadow-<date and time>` and writes the
   new one: MySQL mode on the PHP hub's database; `[icinga] metric_store` and `store_uuid` of the
   PHP hub's metric store of Icinga performance data, whose RRD files hold the production
   history, and in SQLite mode its `spool_directory`; the mark of the switch, `[hub] switched`,
   in either mode, from which on the hub issues an enrollment token without `--node`
   ([SEC-tokens-name-node-until-switch §10](docs/adr/SEC-tokens-name-node-until-switch.md)), and
   which the kept file lacks; then gives that store to `imedge-hub`;
7. MySQL mode: writes the tmpfiles override `/etc/tmpfiles.d/imedge.conf`, which gives
   `/run/imedge` to root, applies it, writes and enables `/etc/systemd/system/imedge-hub.socket`,
   which serves `/run/imedge/node.sock` to the group `imedge-web`, and sets `[node] socket` of an
   edge node beside the hub, `/etc/imedge/node.toml`, to `/run/imedge-edge/node.sock`
   ([API-mysql-hub-serves-local-socket §5–§7](docs/adr/API-mysql-hub-serves-local-socket.md));
   restart that node;
8. starts the hub, and names the certificates without UUID and roles that keep the transition
   mode on: the PHP hub's own and those of nodes not yet reissued.

Where a step after the shadow hub's stop fails, the command undoes the switch and says so: it
puts the edge node's configuration back, disables the socket unit and removes it, removes the
override and applies the node's tmpfiles entry again, gives the metric store back to `imedge`,
puts the shadow operation's `hub.toml` back, in SQLite mode moves the imported database aside as
`shadow-<date and time>-failed/` and the shadow one back, and starts the PHP hub and the shadow
hub again. Where the undo fails as well, it names what failed; `imedge-hub-rollback` then takes
the PHP hub back as after a switch.

Each step's command is an option, such as `--stop-php` and `--start-hub`, for hosts without
systemd and for the tests. Then, on each edge host:

```console
# imedge hub follow <Rust hub UUID>
```

The node continues its change stream at the position the PHP hub stored, or in SQLite mode the
import took, and offers the Rust hub the traps it kept while it followed the PHP hub; each carries
its stable identifier. In SQLite mode, add `[icinga.api]` to `hub.toml`, since the import takes no
Icinga API, and restart the hub; a hub in MySQL mode forwards no trap to Icinga
([specification, *Constraints*](docs/SPECIFICATION.md#constraints)).

**Icinga performance data in MySQL mode.** A hub in MySQL mode reads no spool of Icinga 2's
performance data (same constraint): from the switch on, nothing writes the RRD files of the PHP
hub's metric store of Icinga performance data, whose graphs in Icinga Web 2 stop at the switch, and
the spool directory of Icinga 2's perfdata writer grows by every check result. Where those graphs
matter, switch in SQLite mode, whose hub writes them; an all-in-one node cannot (see below).
Otherwise either keep the spool, which the PHP hub reads after a rollback, and watch its file
system's free space, or, once no rollback is wanted, stop Icinga 2's writer (`icinga2 feature
disable perfdata` and a reload of Icinga 2) and remove the spool's files.

**Check.** `imedge-hub stream <node UUID>` shows each node's stream flowing from the PHP hub's
position; `imedge rpc --command node.getHubSettings` on each edge host shows the Rust hub as
followed; Icinga Web 2 shows the nodes and stores a target; the PHP hub stays stopped and
disabled; `imedge-hub certificates` lists the certificates still to reissue.

**The bound until the acceptance.** Until the acceptance, each edge node keeps its peer link to
the PHP hub, the transition mode for the PHP hub's certificate, and every entry of its change
stream above the PHP hub's position, past 72 hours
([API-hub-link-protocol §8, §18](docs/adr/API-hub-link-protocol.md)). Accept
within 7 days of the switch. A node keeps at most 500,000 entries of its stream; a node that writes
more than about 70,000 entries a day reaches that sooner and trims entries the PHP hub would need,
so accept before `500,000 / entries per day` days have passed for it. Its health report does not
show that fill yet; a node with many targets and frequent changes counts as such a node.

**Accept**, once the Rust hub serves every node:

1. Reissue each certificate `imedge-hub certificates` lists without UUID and roles, then remove
   `php-ca/` from the state directory, so that the overview lists none; an edge node whose
   configuration does not name `transition-mode` keeps it on until then
   ([SEC-mtls-node-identity-roles §6](docs/adr/SEC-mtls-node-identity-roles.md)).
2. On each edge host, `imedge hub accept`; the node closes its peer link to the PHP hub, turns
   the transition mode off, and drops the PHP hub's floor.
3. Remove the PHP hub's CA
   ([SEC-hub-ca-one-online-key §20](docs/adr/SEC-hub-ca-one-online-key.md)): on each edge host,
   delete the PHP hub's CA certificate from the file that `[mesh] ca` of `node.toml` names, with
   the PHP hub's entry of `[mesh.peers]`, and restart the node, which reaches the hub over
   `[hub-link]` with the hub's own CA; on the hub host, delete the PHP hub's key
   `/var/lib/imedge/.imedge/CA/ca_key.pem`. No command of the node does this yet.
4. Remove what serves no rollback: the shadow hub's own RRD files below `/var/lib/imedge-hub`,
   SQLite mode's `shadow-<date and time>/`, and MySQL mode's copy `imedge_shadow`. Uninstall the
   PHP hub.

**Roll back**, before the acceptance, as root on the hub host:

```console
# imedge-hub-rollback
```

It refuses an override or a socket unit the switch did not write; otherwise it disables and stops
`imedge-hub.socket` and the hub, moves the override and the unit into
`/var/lib/imedge-hub/rolled-back-<date and time>`, applies the node's tmpfiles entry, which gives
`/run/imedge` back to `imedge`, gives the PHP hub's metric store back to `imedge`, the one
`[icinga] metric_store` of `/etc/imedge-hub/hub.toml` names (`--config <file>`, or
`--store <directory>` in its place), and starts the PHP hub. Then, on each edge host,
`imedge hub follow <PHP hub UUID>`, and restore `hub.toml` from `hub.toml.shadow-<date and time>`
for shadow operation. In MySQL mode the PHP hub starts on the same database, which keeps every
row the Rust hub wrote
([DAT-mysql-mode-ends-with-rest §7](docs/adr/DAT-mysql-mode-ends-with-rest.md)).
In SQLite mode it starts on its own database, which the import left unchanged: **every write over
REST since the switch is lost**, since the PHP hub's database never received it.

**A PHP node of the role all-in-one**, the PHP hub where it polls as well, splits into the hub
and an edge node beside it on the same host
([ARC-roles-and-protocol-crates §8](docs/adr/ARC-roles-and-protocol-crates.md)), in this order:

1. Before the switch, with the PHP node running, after `packaging/install.sh --hub`, which
   installs the hub alone there, without the edge's program and `/etc/imedge`: the edge's program
   is `bin/imedge` of the unpacked edge node archive (here
   `/root/imedge-node-<version>-x86_64`), or the release binary `imedge` built as in *Installing
   the node* in a copy of the repository, and the directory takes the edge's configuration:

   ```console
   # install -d -m 0755 /etc/imedge
   # imedge-hub migrate-php --edge-program /root/imedge-node-<version>-x86_64/bin/imedge
   ```

   writes `/etc/imedge-hub/hub.toml`, MySQL mode on the copy `imedge_shadow` of the node's
   database under a new UUID, with the password in `/etc/imedge-hub/mysql.password`;
   `/etc/imedge-hub/php.toml`, which names the node's database for the switch; and, by
   `imedge import-php --beside-hub`, `/etc/imedge/node.toml` of the edge node, which keeps the
   PHP node's UUID, leaves out the inventory feature and the metric store of Icinga performance
   data, which stay with the hub, and binds `/run/imedge-edge/node.sock`. `--edge-program` names
   the Rust edge's program, since the PHP node's package still owns `/usr/bin/imedge`.
2. Copy the database into `imedge_shadow` and run the hub in
   [shadow operation](#shadow-operation-of-the-hub); the edge part does not run yet, since the
   PHP node polls.
3. Switch: have each Redis of the PHP node save its data, as step 4 of
   [**2. Switch one edge node**](#switching-an-edge-node-from-php-to-rust) says, then
   `imedge-hub switch /etc/imedge-hub/php.toml`, which stops the PHP node, polling and all, and
   moves the hub onto the node's database.
4. Then start the edge part: replace the PHP node's packages by the Rust node's as step 5 of
   **2. Switch one edge node** says; move the configuration of step 1 aside, which shows what
   the edge part takes, and migrate the PHP node's state and RRD files with
   `imedge migrate-php --beside-hub --hub-position <the position the node's database holds for
   the node's UUID> --output /etc/imedge/node.toml`; enroll the edge part at the hub
   (`imedge enroll`) and `systemctl enable --now imedge`. No test runs this step yet; the tests
   start the edge's program with the configuration of step 1.

An all-in-one node switches in MySQL mode alone, since `imedge-hub migrate-php` writes a hub of
MySQL mode and the edge part leaves the metric store of Icinga performance data out. Its graphs of
Icinga performance data stop at the switch, since a hub in MySQL mode reads no spool
([specification, *Constraints*](docs/SPECIFICATION.md#constraints)), and the remedy of a switch in
SQLite mode does not apply.

The rollback stops the edge part first: `imedge-rollback-php --start true`, which stops and
disables it and installs the PHP node's packages again without starting the PHP node; then
`imedge-hub-rollback`, which stops the hub and starts the PHP node.

**What the Dev Container proves.** `crates/imedge-contract-tests/switch-hub.py` follows this
runbook, the switch and the rollback, in MySQL and SQLite mode, against the PHP hub of
`php-mesh.py`, with two Rust edge nodes in shadow operation and Icinga Web 2: the PHP hub's stop
ends its daemon and every worker and frees its listener, the switch checks the listener itself;
each edge node streams on to the hub from the PHP hub's position, without an error, and the
positions the hub stores start there and never step back; after the rollback it streams on to the
PHP hub; the rows of the targets and their RRD files, and the values of sampled RRD
files of the edge nodes, are the same after the switch; Icinga Web 2 shows the nodes before,
during (its pages arrive without an error of PHP while no hub runs), and after the switch, and
stores a target through its form. It runs the steps of systemd by commands of its own; the hub's
Icinga RRD files, which the PHP hub of `php-mesh.py` does not write, `systemd-tmpfiles` at a
reboot, the units, the packages, and the all-in-one order above are left to the tests of
`crates/imedge-hub/tests/switch.rs`, which run the switch on the output of `migrate-php`, and to
the operator: no test applies tmpfiles at a reboot.

### Switching an edge node from PHP to Rust

Step 1 of the migration switches the edge nodes one at a time against the unchanged PHP hub, each
with its own rollback ([OPS-edges-switch-one-by-one](docs/adr/OPS-edges-switch-one-by-one.md)).
The PHP hub, its database, and Icinga Web 2 stay as they are throughout.

The switch, the shadow operation's comparison, and the rollback run on RHEL, Alma Linux, and Rocky
Linux 8 and 9 alone. They rest on the PHP node's packages, which exist for these distributions
alone: the switch records and removes them with `rpm` and `dnf`, and the rollback installs them
again with `dnf`. On the other distributions the node is installed new
([Installing the node](#installing-the-node)), with no PHP node to switch from.

**Known limits of step 1** that an operator meets:

- After a switch the hub keeps the rows the PHP node wrote for a target until the Rust node has
  polled the target with every scenario of its plan and got each whole answer. A row that
  changed is updated at the hub at the first poll that yields it; a row that no scenario yields
  is deleted only then. A target that does not answer, or whose scenario never gets its whole
  answer, keeps the PHP node's rows.
- A hub that reads a node's change stream again from its start, such as one with a fresh
  database, gets the definitions of every RRD file, which the stream keeps, but no row whose
  create fell out of the stream's last 500,000 entries, as from a PHP node.
- A call the hub relays for another node is checked against the hub's certificate, not the
  caller's; only the node's own hub, the peers of `[mesh.peers]`, changes a metric store over a
  link. Whoever reaches the hub can thus have the node send a credential it holds to an address
  of the caller's choice, through a discovery job, a walk, or a target. Name the networks the
  devices live in, and the node sends a stored credential only inside them:

  ```toml
  [snmp]
  allowed-networks = ["10.0.0.0/8", "2001:db8::/32"]
  ```

  A discovery job then sweeps only the addresses of its seed inside them, and is refused when
  none is; a walk or a scenario of an address outside is refused with the error -32006; a target
  outside is held but not polled. Each refusal goes to the journal with the method and the link
  it came over. Without the setting the node behaves as the PHP node and warns once at start;
  the import and the migration of a PHP node write none.
- The PHP hub of the analysed commits ships no credential once its database has migration 15,
  for PHP and Rust nodes alike.
- The node keeps the hub's credentials in memory only; it polls nothing after a restart until the
  hub has connected and handed them over again.
- After a rollback the PHP node does not know the RRD files the Rust node created for instances
  that were new after the switch; it creates files of its own for them.

**1. Shadow operation.** A Rust edge node polls the devices of a PHP edge node beside it, into a
metric store of its own, and a daily comparison holds both against each other:

1. Install the node on a host of its own beside the PHP edge node
   ([Installing the node](#installing-the-node)); it takes the PHP node's program and service
   names. Write a configuration with `imedge init --output /etc/imedge/node.toml`, and add a
   metric store, `[metric-stores."/var/lib/imedge/metrics"]` with a `name` and a new `uuid`, and
   `[snmp] php-scenarios = true`, so that the node polls the scenarios the PHP node polls.
2. Have the hub's CA sign the node's certificate: `imedge csr` on the node, `imedge sign` with
   that request on the hub, `imedge certificate --cert '<signed>'` and
   `imedge trust --ca-cert '<the hub CA>'` on the node. Name the hub under `connections` of
   `[node]` and its node UUID under `[mesh.peers]`; `imedge rpc --command node.getUuid` on the
   hub prints it. Start the node with `systemctl enable --now imedge`. Run `imedge csr`,
   `imedge certificate`, and `imedge trust` as `imedge`, with `runuser -u imedge --`: they write
   the files of `[mesh]` by path and refuse to run as root, before they read anything.
3. In Icinga Web 2 beside the hub, the Rust node appears as a data node under *IMEdge* once it
   is connected. Give it a target of its own for each target of the PHP node, at the same
   address and with the same credential (*Inventory*, *Devices*, *Add*, with the Rust node as
   the data node). The comparison pairs the targets of the two nodes by address.
4. Run the comparison daily on a host that reaches the hub's database and both nodes' data
   directories, for example from a systemd timer:

   ```console
   $ imedge-shadow-compare --php-node <PHP node UUID> --rust-node <Rust node UUID> \
       --mysql-option --defaults-file=/etc/imedge/compare.cnf \
       --rrd <PHP store UUID>=<PHP store>/rrdcached/data \
       --rrd <Rust store UUID>=<Rust store>/rrdcached/data \
       --markdown report.md --json report.json
   ```

   The client takes the database's user and password from the `--defaults-file`, a file of the
   section `[client]` with `user`, `password`, and `socket` or `host`, readable by the
   comparison's user alone; the program passes no password on the command line. It reads the
   rows of every table the hub writes for each pair of targets, and the series of their RRD files
   over the last day (`--period`, `--end`, `--resolution`), within a tolerance of 1 %
   (`--tolerance`, `--absolute-tolerance`). The Markdown groups each difference by target,
   table, and column; the JSON lists them flat, each with its target, table, and column. A file
   that cannot be read, or two files of one instance, is a difference too. It exits 1 when there
   is one, and 2 when the database cannot be read.
5. A node switches once the comparisons show no difference that its scenarios do not explain.
   Remove the Rust node's targets and data node at the hub before the switch.

**2. Switch one edge node.** On the PHP edge node, as root:

1. Note the hub's node UUID: `imedge rpc --command node.getUuid` on the hub.
2. Keep Redis installed: the migration loads the PHP node's Redis dumps with `redis-server`, and
   the Rust node does not need it, so `dnf mark install redis` (dnf 4) or `dnf mark user redis`
   (dnf 5) before step 5 keeps it when the PHP node's package goes. Newer Fedora and RHEL 10 ship
   `valkey` instead of `redis`; mark the package that provides the server there, and pass
   `--redis-server /usr/bin/valkey-server` to the migration where no `redis-server` is on the
   `PATH`. `imedge migrate-php` checks for `redis-server`, or for the
   program `--redis-server` names, before it writes anything. The migration and the node start
   `redis-server` and rrdcached through `setsid` of util-linux (`/usr/bin/setsid` or
   `/bin/setsid`), which every distribution this runbook names installs; without it they refuse.
   Each must serve in the process started: a `--redis-server` or an `[rrd] rrdcached` program
   that forks or daemonizes, such as a wrapper that does not `exec` the server, is refused.
3. Let the hub catch up: the Rust node's change stream starts above the last position the hub
   stored for the node, and an entry of the PHP node above it never reaches the hub. Compare the
   PHP node's last position, `last-generated-id` of
   `redis-cli -s /var/lib/imedge/redis/redis.sock XINFO STREAM db-stream-<node UUID>`, with the
   hub's, `SELECT db_stream_position FROM datanode WHERE uuid = UNHEX(REPLACE('<node UUID>',
   '-', ''))` in the hub's database. The hub reads every 2 s; once both are equal, go on at once.
   The migration of step 6 compares both again and refuses while the hub's lies below the PHP
   node's. An entry the PHP node writes after this check and before `systemctl stop` of step 4
   then shows as such a refusal. Where the hub's position still moves, migrate again in a few
   seconds: the hub's database may lag a moment behind the hub's own copy of the stream.
   Otherwise start the PHP node again with `imedge-rollback-php`, which finds nothing of the
   refused migration to move aside, and repeat from here. `--force`
   migrates anyway and warns: the migration takes the PHP node's rows over as they are then, so
   the hub keeps the row that entry changed, created, or deleted as it was until it changes again.
4. Have each Redis of the PHP node save its data, the node's and each metric store's:
   `redis-cli -s /var/lib/imedge/redis/redis.sock SAVE` and
   `redis-cli -s <store>/redis/redis.sock SAVE`. Redis also saves as it shuts down, but only
   where the stop of the PHP node reaches it as a clean shutdown; SAVE makes the dumps current
   either way. The migration refuses a store that holds RRD files but no dump. Stop the PHP
   node: `systemctl stop imedge`.
5. Replace the PHP node. First record its packages, the PHP features with it, for the rollback
   of **4.**, in a directory of root's alone, since root installs what the list names:
   `install -d -m 0700 -o root -g root /var/lib/imedge-rollback`, then
   `rpm -qa --qf '%{NAME}\n' 'imedge-*' > /var/lib/imedge-rollback/php-packages`. The home of
   the service user is no place for it: the user `imedge` could change the list, or plant a
   symlink where root writes it.
   Then remove the enable link of its service, `systemctl disable imedge`: removing the package
   leaves the link behind. Then `dnf remove imedge-node`, which removes the PHP features
   with it, and install the Rust node ([Installing the node](#installing-the-node)). The PHP
   node's files under `/var/lib/imedge` and its metric stores stay.
6. Migrate: `imedge migrate-php --peer <hub address>=<hub UUID> --hub-position <position>
   --output /etc/imedge/node.toml`, one `--peer` for each address the PHP node connects to. Keep
   `--output`: without it the configuration goes to standard output, and TOML leaves the C1
   controls (U+0080 to U+009F) as they are in a name or path `imedge` chose, where root's terminal
   may act on them. The migration needs the position the hub stored for the node, one of two ways:
   - `--hub-position`: the hub's position of step 3, read again at the hub now that the PHP node
     has stopped; the hub reads nothing more of a stopped node, so the value is exact.
   - `--hub-mysql-option=--defaults-file=/etc/imedge/compare.cnf` in its place: the migration
     reads the position with the `mysql` client (`--hub-mysql`, `--hub-database`, by default
     `mysql` and `imedge`) from a defaults file as the comparison's of step 1, of a user that
     may read `datanode`; the edge node needs the client and a route to the hub's database.

   The migration first reads everything and writes nothing: it refuses neither way or both of them,
   a field it has no place for, a file of an earlier migration (`pki`, the state store, a store's
   inventory), a missing `redis-server` or dump, and a hub's position it cannot read or that lies
   below the PHP node's last position, naming both positions. `--force` goes on past the hub's
   position with a warning. Then it imports the configuration, copies the PHP node's certificate,
   key, and the hub's CA into `/var/lib/imedge/pki`, takes over the RRD files of each metric store
   with the PHP node's UUIDs and the rows the PHP node wrote to the hub, and starts the change
   stream above the higher of the hub's position and the PHP node's last one, warning where that
   lies more than a minute ahead of the clock. Once running, the node warns in the journal when its
   hub asks from below that position, as after `--force`: the hub misses the entries in between. It
   runs as root in directories the user `imedge` owns, which could put a link there to a file or
   directory of root's while the migration runs. So the migration opens each directory on the way
   from `/` without following a link or a `..`:
   - where it reads a file of the PHP node: its configuration, certificate, key, and CA, the
     directory of trusted CAs, and the Redis dumps. It refuses a link, an entry that is no regular
     file, and a file with a second hard link, before it writes anything. It loads a copy of each
     dump, of at most 1 GiB, into a `redis-server` that runs as `imedge` with
     `--sanitize-dump-payload yes` (Redis 6.2 or later), and it refuses a store's map that names
     an RRD file other than `<two hex digits>/<32 hex digits>.rrd` below the data directory.
     `redis-server` and each store's rrdcached run in a session of their own, without the
     terminal of the migration, with no environment but `PATH`, and with no descriptor of the
     terminal, so that `imedge` cannot type into root's shell through them.
   - where it writes a file: the key, certificate, and CA, and the state store. A link there refuses
     the migration before it writes anything.
   - where each store's rrdcached works. It starts rrdcached as `imedge`, so that its journal,
     socket, and RRD files are `imedge`'s, made with that user's rights alone. It makes
     `rrdcached`, `rrdcached/data`, and `rrdcached/journal` where they are missing and gives them
     to `imedge` first. It refuses a link in place of one of them, a store or rrdcached directory
     `imedge` cannot write to, and a directory on the way that `imedge` cannot enter, before it
     writes anything.

   Run as root, it refuses each directory on these ways, each store, and rrdcached's directories
   where every user may write to them without the sticky bit, naming the directory and the
   `chmod o-w` or `chmod +t` that fixes it, before it writes anything. It refuses each of them,
   and each directory of the PHP node's files it reads, that a user other than root and the user
   of `--owner` owns, naming the directory: name another path, or give a directory that serves
   the node alone to that user.

   Last, it gives what it wrote as root to the service user and its group, `imedge` (`--owner`,
   `--group`, by name or number): the directory `pki` where it made it, the key, certificate, and
   CA, the state store, and each store's `imedge-rrd-inventory.jsonl`. A directory it made further
   out on the way to `pki` stays root's, of mode 0755. So no `chown -R` by hand is due. There it
   refuses a link, a file with a second hard link, and an entry owned by another user than root or
   `imedge`, gives the rest, and fails naming each one it refused; the node is migrated, but find
   out who put that in place before step 7. What it still opens by path: each
   store's inventory, whose directory it checks just before (a link swapped onto the way in between
   is followed), the sockets of rrdcached and `redis-server`, which it connects to, and `--output`
   and the environment files, which are root's.

   A link anywhere on these paths stops the migration, a link an administrator made too, such as
   `/var/lib/imedge` linked to `/data/imedge`, or a store on a linked mount. Name the real paths
   instead: the home directory with `--home`, `pki` with `--pki`, and each store as the PHP node
   lists it under `registered-metric-stores` in `.imedge/feature/metrics.json`.
7. Start the node: `systemctl enable --now imedge`.

**3. Check the switch.** At the hub, `datanode.db_stream_position` of the node moves on and
`db_stream_error` stays NULL; `imedge rpc --command node.getConnections` on the hub lists the node
as connected. The rows of the node's targets are still there; once the node has polled a target
with every scenario, they hold what the device answers, and a row of an interface or entity that
is gone is deleted. `rrd_file` holds one file per measured instance, and the hub's log shows no
`Ignoring duplicate key` of `rrd_file`. On the node, `rrdtool last` of an RRD file the PHP node
created moves on. The other edge nodes keep running PHP. Then check Icinga Web 2 by hand, at the
hub and on the edge node:

- web-grapher: open a graph of a target of the node; it renders and goes on past the switch.
- Node views: the node's page lists its connections, metric stores, features, and its change
  stream (`node.getDbStream`).
- Discovery views: start a discovery job of a small range, see it in the list, follow its
  results as they come, stop it, and delete it.

**4. Roll back.** On RHEL, Alma Linux, and Rocky Linux 8 and 9 alone, where the PHP node's
packages exist, as the switch. `imedge-rollback-php` on the edge node reads the PHP node's
packages that step 5 recorded in `/var/lib/imedge-rollback/php-packages`. It refuses before it
changes anything:

- without that list, or without `imedge-node` in it;
- where the list or `/var/lib/imedge-rollback` is a symlink, is not owned by root, or may be
  written by group or others;
- where a line of the list is not a name `imedge-<lower-case letters, digits, and hyphens>`:
  no version, no `.rpm` file, and no other package.

It downloads them first (`dnf install --downloadonly`) and stops at once where it cannot, the Rust
node untouched. Then it stops the Rust node and removes its enable link, the socket unit of traps
first where the installation put it, since a trap on its port would start the service again
(`systemctl disable --now imedge-traps.socket`, then `systemctl disable --now imedge`). It installs
exactly the recorded packages, whose files replace the program, service, and tmpfiles entry of
[Installing the node](#installing-the-node). Where that install fails, the Rust node's program and
files stay in place, and `systemctl enable --now imedge` starts it again, and
`systemctl enable --now imedge-traps.socket` its port of traps. An rpm transaction that got part way
may have replaced some of them already, though: `rpm -qf /usr/bin/imedge` names a package then, and
`dnf history info` shows the install; a rerun of the rollback then completes it. Then it moves the
Rust node's own files aside to `/var/lib/imedge-rollback/rolled-back-<date>` (the configuration,
state store, `pki`, the stores' inventories, and the socket unit
`/usr/lib/systemd/system/imedge-traps.socket`, which no package of the PHP node owns and which would
start the PHP node's service of the same name), and starts the PHP node with
`systemctl daemon-reload` and `systemctl enable --now imedge`; the package list then goes aside too.
A later switch to the Rust node installs the socket unit again. It leaves itself and
`imedge-shadow-compare` in place, names no package owns, and the tmpfiles entry
`/usr/lib/tmpfiles.d/imedge-edge.conf`, which no package owns either: systemd-tmpfiles still makes
the empty directory `/run/imedge-edge` at each boot, and `rm` of the entry ends that. It also leaves
`/etc/sysctl.d/60-imedge-ping.conf` where the installation wrote it, as on a release 8 whose range
is empty (see ICMP above). The file is harmless: it admits the group `imedge` to unprivileged ICMP
sockets, besides the groups admitted before. To remove it, `rm /etc/sysctl.d/60-imedge-ping.conf`;
the range it set lasts until the next boot, or until `sysctl -w net.ipv4.ping_group_range='1 0'`
sets the empty range again at once. It touches neither the hub nor its database. Check as in step 3
that the hub reads the PHP node's stream again.

**In the Dev Container.** The whole procedure runs against a PHP hub with MariaDB and two PHP
edge nodes, after `bench/setup.sh` once:

```console
$ python3 crates/imedge-contract-tests/php-mesh.py --php .scratch/bench-02/php
$ export <the IMEDGE_MESH_* variables it prints>
$ cargo build -p imedge-node -p imedge-adapter-php-hub --bins
$ python3 crates/imedge-contract-tests/switch-edge.py --binary target/debug/imedge \
    --compare target/debug/imedge-shadow-compare
```

`switch-edge.py` starts a second PHP edge node whose target shares the address of the first node's,
switches it to Rust by the steps of **2.** but the replacement of step 5, runs the comparison of the
first, PHP node against the Rust node, which is the shadow operation of the two, checks what **3.**
names but Icinga Web 2, rolls back, and checks again. It stands in for `dnf` and `systemctl`, which
the Dev Container lacks. With `--change` the device changes between the stop of the PHP node and the
start of the Rust node, and the script checks that the hub's rows of the Rust node's target follow
the device as the first, PHP node's rows do; the device stays changed until `php-mesh.py` stops.
With `--hub-position` the script names the hub's position to the migration, as read at the hub after
the stop, instead of the migration reading it through `mariadb`.
`crates/imedge-contract-tests/hub-rows.py` holds the rows a Rust and a PHP node write for one walk
against each other in the same mesh. With `--hubs` it holds the rows the PHP hub and a Rust hub in
MySQL mode write for the same Rust node against each other, the Rust hub on a database `imedge_rust`
beside the PHP hub's; `--web` then requests the views of Icinga Web 2 on that database over HTTP.

The checks of Icinga Web 2 run in the Dev Container too. `bash bench/icingaweb2.sh install`
fetches releases of Icinga Web 2, its libraries, and the IMEdge module into
`.scratch/icingaweb2`, each pinned by its SHA-256, and the incubator's Composer dependencies,
pinned by the commit references of its lock file. It installs chromium as the headless browser.
Then
`bash bench/icingaweb2.sh serve .scratch/icingaweb2 hub 8081 <hub socket> <hub mysql.sock>`
serves Icinga Web 2 beside the hub of `php-mesh.py`, with `IMEDGE_MESH_HUB_SOCKET` and the
`mysql.sock` beside the hub's home. With a Rust node's socket in place of the hub's, an instance
of another name stands for Icinga Web 2 on that edge node. The module reaches its node at the
fixed `/run/imedge/node.sock`, so one instance runs at a time; the script's header says why and
how it works around two quirks of this setup. Discovery asks UDP port 161 alone:
`bash bench/icingaweb2.sh responders .scratch/icingaweb2 <hub>/sim/data/public.snmprec 127.0.0.2
127.0.0.3` serves the walk of `php-mesh.py` there, for a discovery rule such as `127.0.0.1-6`.

### Capturing the walk of a device

A walk of a real device enters the tests only anonymised. `tools/walks/walks.py` takes it in one
command and writes a report to review; the maintainer runs it where the device is reachable. The
credentials stand in a file only its owner reads, in the syntax of net-snmp's `snmp.conf`, never
on a command line:

```console
$ install -m 600 /dev/null ~/cat9300.conf
$ $EDITOR ~/cat9300.conf      # defVersion 3, defSecurityName, defSecurityLevel authPriv,
                              # defAuthType SHA, defAuthPassphrase, defPrivType AES, defPrivPassphrase
$ python3 tools/walks/walks.py capture --profile cisco-ios-xe --name cat9300-access \
    --credentials ~/cat9300.conf -- 192.0.2.10
```

- `--profile` names the device's file under `profiles/`. The capture walks each SNMP context the
  profile's context scenarios find (Cisco's context mapping, MPLS-L3VPN-STD-MIB's VRFs on Junos, a
  FortiGate's VDOMs), over SNMPv3 by context name or, over SNMPv2c, by the profile's community
  rule. `--context` adds one by hand.
- Without `--credentials`, the variables `WALKS_COMMUNITY`, or `WALKS_USER`, `WALKS_LEVEL`,
  `WALKS_AUTH_TYPE`, `WALKS_AUTH`, `WALKS_PRIV_TYPE`, and `WALKS_PRIV`, give them. The tool runs
  net-snmp with a temporary `snmp.conf` of mode 0600 and refuses `-c`, `-u`, `-A`, and `-X` after
  `--`. It removes every credential and each `--secret` from the walks and never writes them to
  its map.
- It leaves out the route and NLRI tables of `tools/walks/checklist.toml`, writes the raw walks to
  `.scratch/walks/raw/` (they hold everything; they never leave the machine), and the anonymised
  ones, `NAME.snmprec` and `NAME@CONTEXT.snmprec`, to `.scratch/walks/out/`, all with mode 0600.
- The anonymisation drops what the checklist names (communities, users, command lines, the
  extend and logging tables of net-snmp), maps addresses, AS numbers, and MAC addresses to the
  documentation ranges, and replaces names, serial numbers, user names and paths below a home
  directory, and descriptions, the same way across devices through `.scratch/walks/map.json`. It
  then searches the result for every original and writes nothing when one remains.
- For a walk that is to enter the repository, `--keep-processes`, `--drop-mounts`,
  `--keep-installed`, `--neutral-kernel`, and `--replace-text` trim what a host tells of itself
  beyond what the scenarios need; `--help` says how.

Review before anything enters the repository: the report says what was dropped, curated, and
replaced, which text of vendor subtrees no rule covers, and which objects' index the tool could
not place; read those in the walk, and then the whole walk. Copy it to
`crates/imedge-domain/tests/captured/`, run `IMEDGE_WRITE_GOLDEN=1 cargo test -p imedge-domain
--test captured` to write its golden file, and review that too. `python3 tools/walks/walks.py
anonymise` runs the second half on walks taken otherwise.

`bash tools/walks/lab.sh install` and `start` run a lab of two net-snmp agents with an FRR bgpd
each, in a BGP session, inside the Dev Container, with its credentials in
`.scratch/walks/lab/credentials.conf`; `stop` stops it.

## Template

- **Template release:** v0.17.0 — the release of [NUC](https://github.com/hivevm/nuc) this
  repository carries; a project moves the line when it takes up a later one
  ([NUC-releases-are-semver-tags §5](docs/adr/NUC-releases-are-semver-tags.md)).

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the workflow (specification- and ADR-driven, small
reviewable changes), the project layout, the Dev Container, the coding agents, the git hooks, the
integration branches, and the repository settings, and [`CODE_OF_CONDUCT.md`](CODE_OF_CONDUCT.md)
for the community standards we expect of everyone taking part. Security issues: please follow
[`SECURITY.md`](SECURITY.md) instead of opening a public issue.

## License

Released under the MIT License. See [`LICENSE`](LICENSE).
