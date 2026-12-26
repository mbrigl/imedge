# OPS-devcontainer-carries-arm64-musl-headers: The Dev Container and CI carry the musl headers of arm64, so that SQLite builds for aarch64

- **Status:** 🟢 accepted
- **Date:** 2026-12-01
- **Deciders:** Project maintainer
- **Applies to:** .devcontainer/, bench/setup.sh, the build job of .github/workflows/checks.yml, and the C flags of the aarch64 musl build in scripts/check-build.sh

## Context

Agents and humans work inside the Dev Container. The work needs Rust with musl targets, a C
compiler for `ring` and SQLite, and services for tests: an SNMP simulator, rrdcached and
rrdtool, and MariaDB for the PHP node of the baseline and as the source of the import. The
container has no access to the host's Docker daemon
([NUC-container-hides-host-daemon](NUC-container-hides-host-daemon.md)). The build job of CI
installs the same packages for the build (`.github/workflows/checks.yml`).

The hub keeps its central inventory in SQLite, compiled from the source `libsqlite3-sys` bundles
([DAT-central-store-own-schema](DAT-central-store-own-schema.md),
[SEC-no-system-libraries §3](SEC-no-system-libraries.md)). Q-2 asks for static musl binaries for
x86_64 and aarch64. The build script builds every release binary for both targets
(`scripts/check-build.sh`).

A probe with `sqlx` 0.9.1 and `libsqlite3-sys` 0.40.0, which bundles SQLite 3.54.1, found:

- For x86_64 musl, `musl-gcc` of the package `musl-tools` compiles SQLite, and the binary is
  static.
- For aarch64 musl, the build script of `libsqlite3-sys` fails without the C headers of the
  target. clang, which the build script names as the C compiler of aarch64, then falls back to
  the host's glibc headers and stops at `bits/libc-header-start.h`.
- `ring` builds for aarch64 without those headers, since its C code includes no header of a C
  library.
- With the headers of Debian's `musl-dev` 1.2.5 for arm64 and the flags
  `-nostdinc -isystem <resource directory of clang>/include -isystem
  /usr/include/aarch64-linux-musl`, the build passes. `readelf` finds no `NEEDED` entry and no
  `INTERP` header in the binary.
- `musl-dev:arm64` installs through dpkg's multiarch, after `dpkg --add-architecture arm64`. Its
  dependencies bring a cross GCC for aarch64 glibc (`gcc-aarch64-linux-gnu`) and its libraries,
  about twenty packages in all, which the build does not use.

The build job of CI runs on Ubuntu, whose archive serves arm64 packages from a host of its own
(`ports.ubuntu.com`), not from the mirror of the runner image.

## Decision

We will give the Dev Container on the Rust image, and the build job of CI, the musl headers of
arm64.

1. The image is `mcr.microsoft.com/devcontainers/rust` on its major version tag with Debian trixie.
2. The postCreateCommand installs musl-tools, clang, rrdtool, rrdcached, snmp, mariadb-server,
   pipx, and shellcheck from the Debian archive.
3. The postCreateCommand must add the architecture arm64 to dpkg and install `musl-dev:arm64` from
   the Debian archive.
4. The PHP node, its Redis instances, and its PHP runtime run inside the container for the
   baseline and the comparison tests.
5. The postCreateCommand installs snmpsim with pipx and cargo-deny with Cargo.
6. Test services run as processes inside the container, never as containers of the host.
7. The build job of CI must install `musl-dev:arm64` through dpkg's multiarch from the archive of
   its runner's distribution.
8. `scripts/check-build.sh` must compile the C code of the aarch64 musl target with clang against
   the headers of `musl-dev:arm64` and against clang's own headers alone.
9. `scripts/check-build.sh` must fail before it builds anything when those headers are missing,
   and its message must name `musl-dev:arm64`.

**Out of scope:**

- a separate benchmark host for the baseline of Q-1;
- a cross C toolchain for aarch64 musl, which needs a decision of its own.

## Latitude

- [Container access catalogue entry](../../.agents/skills/propose-adr/concepts/container-access.md)
- How the build job tells apt where the arm64 packages of its distribution lie needs no ADR.

## Alternatives considered

- **The Rust image without the musl headers of arm64**, an earlier decision — the
  aarch64 musl build of SQLite then fails, since clang finds no C headers of the target, and the
  hub cannot ship for aarch64 as Q-2 asks.
- **A Feature for Rust on the template's base image** — needs a lock entry with a digest; the Rust
  image carries the toolchain without one.
- **Docker Compose for test services** — needs the host daemon, which the container must not reach.
- **The headers extracted from the package into a directory of the build, not installed** — the
  probe's way. It needs no multiarch, but it pins a download outside the package manager, which
  checks no signature of it.
- **A cross C toolchain for aarch64 musl**, such as a `musl-cross` build — a compiler and its C
  library from outside the Debian archive, to download, verify, and update by hand.
- **No aarch64 build of `imedge-hub`** — a change of Q-2 by the specification, which names RHEL
  on aarch64.
- **zig as the C compiler** — it carries the headers of musl for every target, but it is no package
  of Debian trixie, and it adds a toolchain.

## Sources / Prior art

- [Dev Containers Rust image](https://github.com/devcontainers/images/tree/main/src/rust)
- [Debian multiarch](https://wiki.debian.org/Multiarch/HOWTO)
- [Debian package `musl-dev`](https://packages.debian.org/trixie/musl-dev)
- The build script of `libsqlite3-sys`, which compiles the bundled source with the C compiler
  and flags of the `cc` crate:
  <https://github.com/rusqlite/rusqlite/blob/master/libsqlite3-sys/build.rs>
- The environment variables of the `cc` crate, `CC_<target>` and `CFLAGS_<target>`:
  <https://docs.rs/cc/latest/cc/#external-configuration-via-environment-variables>
- [Ubuntu ports](http://ports.ubuntu.com/ubuntu-ports/), the archive of Ubuntu's arm64 packages

## Consequences

- Positive: one container holds toolchain and test services.
- Positive: SQLite builds for both release targets in the Dev Container and in CI, from packages of
  the distribution's signed archive.
- Positive: the build script names the missing package instead of failing deep in a build script
  of a crate.
- Negative / trade-offs: a longer first build of the container, and about twenty packages more,
  among them a cross GCC that the build does not use.
- Negative / trade-offs: the build job of CI changes the apt sources of its runner, which a change
  of the runner image can break; the weekly run of the workflow shows it.
- Follow-ups: whether the PHP node for the baseline runs inside the container or on a separate host.

## Enforcement

The self-test of the build script, `scripts/test-check-build.sh`, cites this ADR with
`Verifies:`. One of its cases points the build script at a directory without the headers, and the
build script must fail before cargo builds anything, naming `musl-dev:arm64`.
`scripts/check-build.sh` cites this ADR with `Verifies:` in its header. Its static release step
builds `imedge-hub` for aarch64 musl, which compiles SQLite with the flags of clause 8. It fails
in every environment that lacks the headers. The rules `devcontainer/` of nuc, which
`nuc gate` runs, hold the socket, Feature, and git rules.

**Not mechanically decidable:** the image and the packages of clauses 1 to 5 show only in a built
container, and CI builds none. The review reads them in `.devcontainer/devcontainer.json` and
`bench/setup.sh`. The review also holds clause 6.
