# OPS-node-and-hub-released-apart: The edge node and the hub are released apart, each by a tag of its own, as static archives that a workflow drafts

- **Status:** 🟢 accepted
- **Date:** 2026-12-14
- **Deciders:** Project maintainer
- **Applies to:** the versions of `crates/imedge-node/Cargo.toml` and `crates/imedge-hub/Cargo.toml`, the tags `node-v*` and `hub-v*`, `packaging/release.sh`, `packaging/notices.py`, `packaging/licenses/`, `scripts/test-release.sh`, `.github/workflows/release.yml`, the option `--hub` of `packaging/install.sh`, and its installation of an archive's `licenses/`

## Context

The edge node and the hub are done enough to run outside the Dev Container. Until now an operator
built the release binaries in a copy of the repository and ran `packaging/install.sh` there
([README, *Installing the node*](../../README.md#installing-the-node)). No release existed, and
every crate shared the version `0.1.0` of the workspace.

The maintainer asked on 2026-12-14 for a workflow that releases the edge node and the hub as
separate versions. The two programs move at different speeds:

- An installation runs one hub and many edge nodes. Edge nodes switch one at a time
  ([OPS-edges-switch-one-by-one](OPS-edges-switch-one-by-one.md)), so a fix of the edge node has to
  ship without a new hub, and the other way round.
- They talk over a hub link whose major versions each build announces and negotiates
  ([API-hub-link-drops-deleted-nodes](API-hub-link-drops-deleted-nodes.md); `VERSIONS` of
  `crates/imedge-link/src/lib.rs`). A shared version is therefore not what keeps them compatible.
- The hub has two builds. The Cargo feature `mysql` compiles the MySQL mode in, and a build
  without it holds no MySQL client
  ([DAT-mysql-mode-ends-with-rest §1](DAT-mysql-mode-ends-with-rest.md)).

The release binaries are static for x86_64 and aarch64 with musl (Q-2), so one archive per
architecture serves every distribution of the specification's constraints. The maintainer needs no
RPM (2026-11-29).

A production build needs a base of the roles extension of its own, from the build variable
`IMEDGE_ROLES_OID_BASE`. Without it, the build takes the test base `1.3.6.1.4.1.32473` of
RFC 5612. Every node and hub of an installation must share the base
([README, *Build, Test & Run*](../../README.md#build-test--run)).

`packaging/install.sh --hub` installed the edge node too on a host without the PHP node, and so
needed the edge's binaries. With separate archives, a hub archive would then not install alone.

The maintainer chose on 2026-12-14:

- tags `node-v<version>` and `hub-v<version>`;
- two hub archives, without and with the feature `mysql`;
- `--hub` installs the hub alone;
- without a base of its own, a build with the test base, marked as a pre-release with a warning.

## Decision

We will release the edge node and the hub apart, each by a tag at its crate's version, as static
archives that a workflow drafts.

1. **Versions.**
   - `crates/imedge-node/Cargo.toml` and `crates/imedge-hub/Cargo.toml` must each carry a version
     of their own, not the workspace's.
   - A version must be `<major>.<minor>.<patch>`, with an optional pre-release suffix `-<id>`.
   - The maintainer raises a version in the pull request that precedes its tag.
2. **Tags.**
   - The tag `node-v<version>` must release the edge node, and `hub-v<version>` the hub.
   - `packaging/release.sh` must refuse a tag whose version differs from the version of its crate.
   - `.github/workflows/release.yml` must refuse a tag on a commit that is not on `main`.
3. **Archives.** `packaging/release.sh` must build, per target `x86_64-unknown-linux-musl` and
   `aarch64-unknown-linux-musl`:
   - for a node tag, `imedge-node-<version>-<arch>.tar.gz` with `bin/imedge` and
     `bin/imedge-shadow-compare`;
   - for a hub tag, `imedge-hub-<version>-<arch>.tar.gz` with `bin/imedge-hub` built without the
     feature `mysql`;
   - for a hub tag, `imedge-hub-mysql-<version>-<arch>.tar.gz` with `bin/imedge-hub` built with
     the feature `mysql`.
4. **Content of an archive.**
   - Each archive must hold one directory with `bin/`, the files of `packaging/`, `LICENSE`,
     `THIRD-PARTY-NOTICES.md`, `licenses/`, and `VERSION`.
   - `licenses/THIRD-PARTY-LICENSES.md` must hold the licence files of every crate the archive's
     programs link, but the crates of the workspace. `packaging/notices.py` writes it.
   - `packaging/release.sh` must refuse a linked crate without a licence file.
   - `licenses/rust-library-COPYRIGHT.html` must be the file of the toolchain that notices the
     Rust standard library.
   - `licenses/musl-COPYRIGHT` and `licenses/libunwind-LICENSE.TXT` must be the licences of musl
     and libunwind, which the musl targets link statically. `packaging/licenses/` keeps them.
   - `VERSION` must name:
     - the product and its version, the target, and the commit;
     - the major versions of the hub link the build speaks;
     - the base of the roles extension.
   - Beside each archive, a file `<archive>.sha256` must hold its SHA-256.
5. **Installation.**
   - `packaging/install.sh --hub` must install the hub alone, on every host.
   - A host that runs the edge node and the hub must install each from its own archive.
   - `packaging/install.sh` must install the `licenses/` of a release archive into
     `/usr/share/doc/imedge/node`, and with `--hub` into `/usr/share/doc/imedge/hub`.
   - It must replace the files the last installation put there.
   - It must follow no link in `licenses/`.
6. **Workflow.**
   - `.github/workflows/release.yml` must run on the push of a tag of clause 2.
   - It must create the release as a draft, with the archives, their checksums, and `SHA256SUMS`.
   - A maintainer must publish the draft.
7. **Base of the roles extension.**
   - The workflow must take the base from the repository variable `IMEDGE_ROLES_OID_BASE`.
   - Without the variable, the workflow must build with the test base.
   - It must then mark the release as a pre-release, and its notes must say that the release is
     not for production use.
   - `packaging/release.sh` must warn when it builds with the test base.
8. **Compatibility.**
   - An edge node and a hub work together when their builds share a major version of the hub
     link.
   - A release that drops a major version of the hub link must raise its own major version.

**Out of scope:**

- packages of a distribution, such as RPM or deb;
- signatures of the archives beyond their checksums;
- a release of the Icinga Web 2 module or of the PHP programs;
- the release of the template, which [NUC-releases-are-semver-tags](NUC-releases-are-semver-tags.md)
  decides for the template repository alone.

## Latitude

- The text of the release notes. It needs no ADR.
- How long the workflow keeps the archives between its jobs. It needs no ADR.

## Alternatives considered

- **One version and one tag for both programs.** Simplest to explain. Every fix of one program
  then ships a release of the other, and an operator cannot tell from the version whether the
  hub changed. The maintainer asked for separate versions.
- **Tags named as the binaries, `imedge-v…` and `imedge-hub-v…`.** The prefix `imedge-v` reads
  as the whole project, and `imedge-hub-v` begins with it.
- **One hub archive, built with the feature `mysql`.** One build serves both modes. A hub in
  SQLite mode then carries a MySQL client it never uses, against the reason of
  [DAT-mysql-mode-ends-with-rest §1](DAT-mysql-mode-ends-with-rest.md). The maintainer chose two
  archives.
- **A hub archive that also carries the edge node.** `install.sh` stays as it was. The hub archive
  then pins a version of the edge node, which separate versions exist to avoid.
- **Refuse a release without a base of its own.** No archive with the test base can reach an
  operator. The maintainer has no enterprise number yet and chose a pre-release with a warning.
- **A release published at once.** Saves a click. A draft lets the maintainer read the notes and
  the archives before anything leaves the repository.
- **Packages of each distribution.** They fit the distribution's tools. The binaries are static,
  the maintainer needs no RPM, and `install.sh` already covers the three families, tested in CI.

## Sources / Prior art

- [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html): the form of a version and its
  pre-release suffix.
- GitHub Actions, workflow syntax, `on.push.tags`, the trigger:
  <https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax>
- [`gh release create`](https://cli.github.com/manual/gh_release_create): `--draft`,
  `--prerelease`, and `--verify-tag`.
- [Reproducible builds, archive metadata](https://reproducible-builds.org/docs/archives/): the
  sorted names, the fixed owner, and the time of `SOURCE_DATE_EPOCH` of the archives.
- [RFC 5612](https://www.rfc-editor.org/rfc/rfc5612): the enterprise number 32473 for
  documentation.
- The build job of `.github/workflows/checks.yml` and `scripts/check-build.sh`: the release
  builds, the hub with its feature `mysql` in a target directory of its own.

## Consequences

- Positive: an operator installs from a downloaded archive, without a toolchain or a copy of the
  repository. A fix of the edge node ships without a new hub (Q-2, and the distributions of the
  specification's constraints).
- Positive: each archive carries the licence texts of what its programs link, as MIT,
  BSD-3-Clause, and the other licences of the dependencies ask of a binary copy.
- Positive: `VERSION` says which base of the roles extension and which hub link a build has, so
  an operator can check that the edge nodes and the hub of an installation fit together.
- Negative: two versions to keep apart, and a pull request that raises a version before each tag.
- Negative: a host with both programs installs two archives, and `install.sh --hub` no longer
  installs the edge node there.
- Negative: every archive carries all of `packaging/`, so a hub archive holds the edge's
  `imedge.tmpfiles` too. `install.sh --hub` never installs it, as
  [API-mysql-hub-serves-local-socket §5](API-mysql-hub-serves-local-socket.md) asks of the hub's
  installation.
- Follow-ups: a base of the roles extension of the maintainer's own, set as the repository
  variable, before the first release for production use. Signatures of the archives, once an
  operator asks for them.

## Enforcement

Tests cite this ADR with `Verifies:`.

- `scripts/test-release.sh` runs `packaging/release.sh` on stand-ins of the programs and asserts:
  - the archive of a node tag and its content (clauses 3 and 4);
  - the two archives of a hub tag, without and with the feature `mysql`, and no program of the
    edge in them (clause 3);
  - the checksum beside each archive, and the lines of `VERSION` (clause 4);
  - the licences of each archive cover the crates of its programs (clause 4);
  - the licences of musl and libunwind in an archive, byte for byte those of `packaging/licenses/`
    (clause 4);
  - the musl each musl target of the toolchain links, the version whose `COPYRIGHT`
    `packaging/licenses/` keeps (clause 4);
  - the licence texts of the crates the edge's programs link, a directory `LICENSES/` of a crate
    included, and no crate of the workspace (clause 4);
  - the refusal of a linked crate without a licence file (clause 4);
  - the warning and the test base in `VERSION` without `IMEDGE_ROLES_OID_BASE`, and the base of
    the variable with it (clause 7);
  - the refusal of a tag whose version differs from the crate's (clauses 1 and 2);
  - the refusal of a tag of neither program, of a version that is no `<major>.<minor>.<patch>`,
    and of another target (clauses 1 to 3).
- `scripts/test-check-install.sh` runs the cases of `scripts/fixtures/check-install.txt`. They
  assert for clause 5:
  - `install.sh --hub` on a new host installs the hub alone and needs no program of the edge;
  - `install.sh` without `--hub` refuses the directory of a hub archive;
  - the licences of an edge archive in `/usr/share/doc/imedge/node`, those of the last installation
    taken away, a directory and a link in `licenses/` not installed;
  - the licences of a hub archive in `/usr/share/doc/imedge/hub`, the edge's left as they are.

**Not mechanically decidable:** clauses 2, 6, and 7 in the workflow, since it runs only on the
push of a tag. The review of a change to `.github/workflows/release.yml` holds the draft, the
pre-release of a build with the test base, and the refusal of a tag off `main`.

**Not mechanically decidable:** clause 4 for libunwind, since the toolchain of the project ships no
copy of its licence to compare with. The review of a change to `rust-toolchain.toml` holds that
`packaging/licenses/libunwind-LICENSE.TXT` is still the licence of the libunwind it links.

**Not mechanically decidable:** clause 8, since no test knows which change of the hub link breaks
an older peer. It is the maintainer's call when tagging. A release that drops a major version of
the hub link raises its own major version.
