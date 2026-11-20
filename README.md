# IMEdge Node (Rust)

[![Checks](https://github.com/hivevm/nuc/actions/workflows/checks.yml/badge.svg)](https://github.com/hivevm/nuc/actions/workflows/checks.yml)
[![Release](https://img.shields.io/github/v/release/hivevm/nuc)](https://github.com/hivevm/nuc/releases/latest)
[![License](https://img.shields.io/github/license/hivevm/nuc)](LICENSE)

A rewrite of the [IMEdge](https://github.com/im-edge) node in Rust: one statically linked
program per host that collects measurements, inventory, status, and discovery results from network
devices and runs side by side with the PHP nodes it replaces. The work is driven by a written
**specification** ([`docs/SPECIFICATION.md`](docs/SPECIFICATION.md)), **Architecture Decision
Records** ([`docs/adr/`](docs/adr/)), and a **migration plan** of tickets for coding agents
([`docs/plan/rust-migration/`](docs/plan/rust-migration/spec.md)).

> For agent instructions, see [`AGENTS.md`](AGENTS.md), the single source of truth for all coding
> agents.

> [!NOTE]
> **This project still carries its template setup.** The one-time steps that turn the scaffold
> into your own project are in [`TEMPLATE-SETUP.md`](TEMPLATE-SETUP.md); ask your agent to run the
> `setup-project` skill to be walked through them, one question at a time. Once you are through
> them, `scripts/test-template-setup.sh --close` removes that file and this note.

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
- Outside the Dev Container: bash 4.4 or later for the checks
  ([NUC-checks-are-bash §1](docs/adr/NUC-checks-are-bash.md)), which macOS does not ship, and
  [`nuc`](https://github.com/hivevm/nuc-tools/releases) for the git hooks
  ([NUC-hooks-run-nuc](docs/adr/NUC-hooks-run-nuc.md))

## Getting Started

> Setting the project up for the first time? Create the repository from the template, with
> **Use this template** on GitHub or with
> `gh repo create <owner>/<name> --template hivevm/nuc --public --clone`. A private repository
> needs a paid GitHub plan for the rulesets of
> [Repository settings](CONTRIBUTING.md#repository-settings).
> The one-time steps are in [`TEMPLATE-SETUP.md`](TEMPLATE-SETUP.md); the close of the setup
> removes this paragraph with that file.

1. Open the repository in VS Code and choose **Reopen in Container**. The Dev Container and the
   preconfigured agent extensions build automatically, and the container enables the repository's
   git hooks with the merge settings they rely on ([Git hooks](CONTRIBUTING.md#git-hooks)). Working
   outside the container? Run the three commands listed there yourself, once per clone.
2. Authenticate your coding agent inside the container (for Claude Code: `claude login`).
3. Start working with the agent. Drive the work from the specification and the ADRs.

## Build, Test & Run

The commands of [OPS-rust-stable-cargo](docs/adr/OPS-rust-stable-cargo.md), with the toolchain
that [`rust-toolchain.toml`](rust-toolchain.toml) pins through rustup.
[`scripts/check-build.sh`](scripts/check-build.sh) runs all of them, the dependency gates of
[SEC-no-system-libraries](docs/adr/SEC-no-system-libraries.md) and the static release builds
included, and [`scripts/check-all.sh`](scripts/check-all.sh) runs that script.

- **Build:** `cargo build --workspace --locked`
- **Test:** `cargo test --workspace --locked`
- **Lint:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and
  `cargo deny check`
- **Run:** `cargo run -p imedge-node -- run --config <file>`; a configuration comes from
  `imedge init` or `imedge import-php`
- **Package:** `packaging/build-rpm.sh x86_64` or `packaging/build-rpm.sh aarch64` builds the RPM
  into `target/rpm/`
- **Benchmark:** `scripts/bench-baseline.sh` measures the baseline of the PHP node, every figure of
  Q-1, inside the Dev Container: two runs back to back on one boot of the host, compared figure by
  figure, in about 3–4 hours and with about 930 GiB free under `/var/tmp`.
  `--compare <report>` holds the last run against an earlier report of the same boot. It runs on
  instruction only, not in `scripts/check-all.sh`

## Usage

The program `imedge` runs the node as the service `imedge`, configured by one TOML file,
`/etc/imedge/node.toml`. The RPM creates that file with a new UUID on its first installation,
unless the configuration of a PHP node is present. Then the operator imports it:

```console
$ imedge import-php --home /var/lib/imedge --output /etc/imedge/node.toml
$ systemctl start imedge
```

The import reads `node.json`, the enabled PHP features and their settings, the registered metric
stores, and `IMEDGE_SOCKET` of the unit's environment files. It refuses a field it has no place
for. The node role follows from the PHP features: with the inventory feature, enabled or holding
settings, the node is all-in-one, otherwise edge; `--role` overrides it, and an edge node that
would hold the inventory's database credentials is refused. `--output` writes a new file readable
by the group `imedge` of the service; `--group` names another. `imedge run` reports readiness to
systemd and stops on SIGTERM.

## Template

- **Template release:** v0.12.0 — the release of [NUC](https://github.com/hivevm/nuc) this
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
