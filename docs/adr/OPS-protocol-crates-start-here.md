# OPS-protocol-crates-start-here: The protocol crates start as members of this workspace and move to a repository of their own once a second consumer builds on them

- **Status:** 🟢 accepted
- **Date:** 2026-12-23
- **Deciders:** Project maintainer
- **Applies to:** the protocol crates, their entries in `Cargo.toml` and `deny.toml`, and their release

## Context

[ARC-protocol-crates-beside-the-core](ARC-protocol-crates-beside-the-core.md) adds protocol
crates for SNMP, ICMP, and TCP. Two projects consume them: this node and the discovery solution.
Where the crates live decides how a consumer reaches them and who changes them.

Forces at `ee33bbdd`:

- The workspace sets `publish = false` for every crate (Cargo.toml, `[workspace.package]`).
- The SNMP crate builds on a patched copy of async-snmp under `vendor/`
  ([OPS-async-snmp-patched-locally](OPS-async-snmp-patched-locally.md)). Cargo applies a
  `[patch]` entry only in the workspace that builds, not in a dependency's manifest. A published
  crate on crates.io cannot depend on a git source or a path.
- `deny.toml` denies unknown git sources (`unknown-git = "deny"`, line 69) and unknown registries.
  A consumer that takes a crate from a git repository must allow that repository.
- The node's tests of the protocols run against simulators and agents of this repository: the
  snmpsim walks, the agent of `tests/common/agent.rs`, and the Dev Container. They stay with the
  adapters, and the task keeps them unchanged.
- The discovery solution is not public yet, and its repository is not known to this project.
- The maintainer's sibling project `mbrigl/opamp-fleet` keeps its shared crates `hivevm-*` in its
  own workspace with `publish = true`, under Apache-2.0. None of them is on crates.io
  (the crates.io API answers that `hivevm-pki` and `hivevm-tls` do not exist, 2026-12-22).

## Decision

We will keep the protocol crates in this workspace until a second consumer builds on them.
Then they move to a repository of their own.

1. Each protocol crate must stand under `crates/` as a member of this workspace.
2. Each protocol crate must carry its own `LICENSE` file and its own `README.md`.
3. Each protocol crate must keep `publish = false` while the SNMP crate needs a patched
   async-snmp. The crates of TCP and ICMP must keep `publish = false` as long as the SNMP crate
   does, so that the protocol crates are released together.
4. A consumer outside this repository must name a protocol crate by a git dependency on this
   repository. The dependency must pin a tag or a commit.
5. The maintainer must move the protocol crates to a repository of their own. The move is due
   once the main branch of the discovery solution depends on one of them. It needs a new ADR.

**Out of scope:** how the patch of async-snmp reaches a consumer; the names of the crates; the
versions and tags of the crates.

## Latitude

- The names of the protocol crates need no ADR. The plan names them, and the maintainer confirms
  them before the first slice.

## Alternatives considered

- **A repository of their own from the start.** It separates the release of the crates from the
  node's. Every slice of the extraction would then span two repositories: a change of the crate,
  a release, and a change of the adapter. The node's tests, which hold the behaviour, would run in
  the second repository only. Cheaper once the extraction is done and the interfaces settle.
- **Inside `mbrigl/opamp-fleet` beside `hivevm-*`.** One home for the maintainer's shared crates.
  That workspace is Apache-2.0, its crates are cut for a fleet agent and server, and its CI knows
  no SNMP simulator. The protocols would follow a project that does not use them.
- **Inside the discovery solution's repository.** The new consumer would own the code, and this
  node would depend on a project whose core it must not know. The node's behaviour would be held
  by tests in a repository that does not run them.
- **Published on crates.io now.** Every consumer gets it by version, and Cargo's resolver shares
  one copy. It needs the patch of async-snmp gone or a published fork first, and the extraction
  would wait for an upstream release.

## Sources / Prior art

- The Cargo Book, "Overriding Dependencies": a `[patch]` section is honoured only in the manifest
  of the workspace root, <https://doc.rust-lang.org/cargo/reference/overriding-dependencies.html>.
- The Cargo Book, "Specifying Dependencies", git dependencies and their `rev` and `tag` keys,
  <https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html>.
- `Cargo.toml`, `deny.toml` (lines 68 and 69), and `vendor/NOTICE.md` at `ee33bbdd`.
- `mbrigl/opamp-fleet` at `a372de81`: `crates/hivevm-pki/Cargo.toml` and
  `crates/hivevm-tls/Cargo.toml`.

## Consequences

- Positive: each slice of the extraction is one change in one repository, held by the old tests.
- Positive: the move to a repository of its own waits for a real consumer and its needs.
- Negative / trade-offs: the discovery solution takes the crates from a repository that holds the
  whole node, and its `deny.toml` must allow that repository as a git source.
- Negative / trade-offs: a consumer pinned to a commit receives no fix until it moves the pin.
- Follow-ups: the move to a repository of its own, its CI, and the releases of the crates.

## Enforcement

A test in `crates/imedge-node/tests/architecture.rs` reads `cargo metadata`. It fails in these
cases (clauses 1 to 3):

- a protocol crate is no member of this workspace;
- a protocol crate may be published while `[patch.crates-io]` names async-snmp;
- a protocol crate lacks `LICENSE` or `README.md` beside its manifest.

It cites this ADR with `Verifies:`.

**Not mechanically decidable:** clauses 4 and 5, which concern repositories other than this one.
The maintainer holds them when the discovery solution first depends on a protocol crate.
