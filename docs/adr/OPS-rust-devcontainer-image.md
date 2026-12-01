# OPS-rust-devcontainer-image: The Dev Container uses the Rust image of Dev Containers

- **Status:** ⚪ superseded by [OPS-devcontainer-carries-arm64-musl-headers](OPS-devcontainer-carries-arm64-musl-headers.md)
- **Date:** 2026-11-27
- **Deciders:** Project maintainer
- **Applies to:** .devcontainer/

## Context

Agents and humans work inside the Dev Container. The work needs Rust with musl targets, a C
compiler for `ring` and SQLite, and services for tests: an SNMP simulator, rrdcached and
rrdtool, and MariaDB for the PHP node of the baseline and as the source of the import. The
container has no access to the host's Docker daemon
([NUC-container-hides-host-daemon](NUC-container-hides-host-daemon.md)).

## Decision

We will base the Dev Container on the Rust image of Dev Containers and run test services as
processes inside it.

1. The image is `mcr.microsoft.com/devcontainers/rust` on its major version tag with Debian trixie.
2. The postCreateCommand installs musl-tools, clang, rrdtool, rrdcached, snmp, mariadb-server,
   pipx, and shellcheck from the Debian archive.
3. The PHP node, its Redis instances, and its PHP runtime run inside the container for the
   baseline and the comparison tests.
4. The postCreateCommand installs snmpsim with pipx and cargo-deny with Cargo.
5. Test services run as processes inside the container, never as containers of the host.

**Out of scope:** a separate benchmark host for the baseline of Q-1.

## Latitude

- [Container access catalogue entry](../../.agents/skills/propose-adr/concepts/container-access.md)

## Alternatives considered

- **A Feature for Rust on the template's base image** — needs a lock entry with a digest; the Rust
  image carries the toolchain without one.
- **Docker Compose for test services** — needs the host daemon, which the container must not reach.

## Sources / Prior art

- [Dev Containers Rust image](https://github.com/devcontainers/images/tree/main/src/rust)

## Consequences

- Positive: one container holds toolchain and test services.
- Negative / trade-offs: a longer first build of the container.
- Follow-ups: whether the PHP node for the baseline runs inside the container or on a separate host.

## Enforcement

`scripts/check-devcontainer.sh` holds the socket, Feature, and git rules.

**Not mechanically decidable:** the image and the packages of clauses 1 to 4 show only in a built
container, and CI builds none. The review reads them in `.devcontainer/devcontainer.json` and
`bench/setup.sh`. The review also holds clause 5.
