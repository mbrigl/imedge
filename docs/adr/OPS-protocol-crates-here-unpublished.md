# OPS-protocol-crates-here-unpublished: The protocol crates stay unpublished in this workspace until their move, MIT-licensed with their notices

- **Status:** 🟡 proposed
- **Date:** 2026-12-31
- **Deciders:** Project maintainer
- **Applies to:** the protocol crates under `crates/`, their entries in `Cargo.toml` and `deny.toml`, their release, the `LICENSE`, `NOTICE.md`, and `license` field of each, and `THIRD-PARTY-NOTICES.md` where it names them
- **Supersedes:** [OPS-protocol-crates-here-under-mit](OPS-protocol-crates-here-under-mit.md)

## Context

[ARC-roles-and-protocol-crates](ARC-roles-and-protocol-crates.md) puts the protocols of
SNMP, ICMP, and TCP into protocol crates: `proto-snmp`, `proto-icmp`, and `proto-tcp`. Two projects
consume them: this node and the discovery solution. Where the crates live decides how a consumer
reaches them and who changes them. A crate also leaves this repository's tree when a consumer
builds it, and, once it moves, for a repository of its own. `THIRD-PARTY-NOTICES.md` at the root of
this repository does not travel with it, so the licence notices it needs have to stand in the
crate.

The forces:

- The workspace sets `publish = false` for every crate (Cargo.toml, `[workspace.package]`).
- The SNMP crate builds on the release of async-snmp from crates.io, with no copy and no patch
  ([OPS-async-snmp-from-its-release](OPS-async-snmp-from-its-release.md)). Nothing in the build
  bars the publication of the protocol crates any longer.
- `deny.toml` denies unknown git sources (`unknown-git = "deny"`) and unknown registries. A
  consumer that takes a crate from a git repository must allow that repository.
- The node's tests of the protocols run against simulators and agents of this repository: the
  snmpsim walks, the agent of `tests/common/agent.rs`, and the Dev Container. They stay with the
  adapters.
- The discovery solution is not public yet, and its repository is not known to this project.
- The maintainer's sibling project `mbrigl/opamp-fleet` keeps its shared crates `hivevm-*` in its
  own workspace with `publish = true`, under Apache-2.0. None of them is on crates.io (the
  crates.io API answered on 2026-12-22 that `hivevm-pki` and `hivevm-tls` do not exist).

The licences:

- `LICENSE` is the MIT License.
- `THIRD-PARTY-NOTICES.md` holds the MIT text of the PHP repositories of im-edge with the holder
  "the copyright holders of im-edge/node, ... and im-edge/tcp-feature". The repositories carry no
  licence file and no copyright line (GitHub's licence API answered 404 for all five on
  2026-12-22). Their `packaging/rh.spec` declares `License: MIT` and names a packager. The
  maintainer settled MIT, and that the notices name no person as holder.
- What the protocols rest on:
  - `proto-tcp` mirrors `im-edge/tcp-feature@c069774`, the attempts of `tcp.check`; the test data
    of the TCP adapter under `crates/imedge-adapter-tcp/tests/golden/` carry a `NOTICE.md`;
  - `imedge-app/src/discovery.rs` mirrors `im-edge/snmp-feature@e264775`, the burst, pause, and
    tail of a sweep; the sweep itself is in the SNMP crate;
  - `imedge-domain/src/discovery.rs` mirrors `im-edge/node@65f829b`, the seed format; it stays in
    the domain;
  - async-snmp is MIT or Apache-2.0 (`crates/proto-snmp/NOTICE.md`).
- `THIRD-PARTY-NOTICES.md` says that a `Mirrors` item rebuilds a format or a method in own words
  and copies no file; a `Derived from` item is redistributed under the MIT licence of im-edge.

OPS-protocol-crates-here-under-mit decided this first. It also decided on the patched copy of
async-snmp, which OPS-async-snmp-from-its-release removed:

- its clause 3 kept `publish = false` "while the SNMP crate needs a patched async-snmp". That
  condition has ended;
- its clause 7, third bullet, named the crate's vendored or patched dependencies, async-snmp among
  them. The crate has none now;
- its *Out of scope* left the reach of the patch to the ADR on the copy;
- its *Enforcement* failed where a protocol crate may be published while `[patch.crates-io]`
  names async-snmp. That case cannot fire now: the structural test of
  OPS-async-snmp-from-its-release fails first on every such patch entry.

The maintainer decided on 2026-12-31, for ticket 02 of the design revision of 2026-12-30:

- one superseding ADR per ADR that still decides on the copy, through `propose-adr`;
- the protocol crates keep `publish = false` until they move to a repository of their own. The
  reason is no longer the patch. Their release, their names, versions, and tags wait for the move.
  The maintainer confirmed this reason on 2026-12-31;
- this successor drops the copy from clause 7's third bullet, from the *Out of scope*, and from the
  *Enforcement*. The *Enforcement* lists only cases that can fire;
- every other clause carries over unchanged in meaning.

## Decision

We will keep the protocol crates in this workspace, unpublished, each licensed under MIT with a
`NOTICE.md` of what it rests on. Once a second consumer builds on them, they move to a repository
of their own.

**Where the crates stand**

1. Each protocol crate must stand under `crates/` as a member of this workspace.
2. Each protocol crate must carry its own `LICENSE` file and its own `README.md`.
3. Each protocol crate must keep `publish = false` until the protocol crates move to a repository
   of their own under clause 5.
4. A consumer outside this repository must name a protocol crate by a git dependency on this
   repository. The dependency must pin a tag or a commit.
5. The maintainer must move the protocol crates to a repository of their own. The move is due
   once the main branch of the discovery solution depends on one of them. It needs a new ADR.

**Their licence and notices**

6. Each protocol crate must declare `license = "MIT"` and carry the text of this project's
   `LICENSE`.
7. Each protocol crate must carry a `NOTICE.md`.
   - It must name each item of the crate that mirrors or derives from a repository of im-edge,
     with the repository and the commit.
   - Where an item derives from such a repository, it must hold that repository's licence text
     with the holder as `THIRD-PARTY-NOTICES.md` writes it.
   - It must name the licence of each dependency that the crate vendors or patches.
8. An item moved into a protocol crate must keep its `Mirrors` or `Derived from` marker.
9. `THIRD-PARTY-NOTICES.md` must point to the `NOTICE.md` of each protocol crate.

**Out of scope:**

- the publication of the protocol crates after their move, which the ADR of the move decides;
- the names of the crates, and their versions and tags;
- the holder named in `LICENSE`, and whether the notices of im-edge name a person;
- the licence of the discovery solution.

## Latitude

- The names of the protocol crates need no ADR. The maintainer confirms them.

## Alternatives considered

- **A repository of their own from the start.** It separates the release of the crates from the
  node's. Every change of a crate would then span two repositories: a change of the crate, a
  release, and a change of the adapter. The node's tests, which hold the behaviour, would run in
  the second repository only. Cheaper once the interfaces settle.
- **Inside `mbrigl/opamp-fleet` beside `hivevm-*`.** One home for the maintainer's shared crates.
  That workspace is Apache-2.0, its crates are cut for a fleet agent and server, and its CI knows
  no SNMP simulator. The protocols would follow a project that does not use them.
- **Inside the discovery solution's repository.** The new consumer would own the code, and this
  node would depend on a project whose core it must not know. The node's behaviour would be held
  by tests in a repository that does not run them.
- **Published on crates.io now.** Every consumer gets it by version, and Cargo's resolver shares
  one copy. The patch no longer bars it. The maintainer chose on 2026-12-31 to wait for the move:
  a release from here would fix names, versions, and tags before the move decides them.
- **Drop clause 3 with the patch.** The workspace's `publish = false` would then stand without a
  decision, and a reader would take it for a leftover of the patch.
- **The ADR of the move as the successor.** It supersedes this decision anyway (clause 5). It
  waits for the discovery solution, and the clauses on the copy would stay in force until then.
- **A normalization by the skill `normalize`.** It restates the whole specification and every ADR
  in force, and may start only once `docs/plan/` holds no ticket. The maintainer chose one
  successor per ADR.
- **MIT OR Apache-2.0.** The custom of Rust crates, and it fits `mbrigl/opamp-fleet` under
  Apache-2.0 too. Content derived from im-edge is MIT alone, so a crate holding such content
  could offer Apache-2.0 only for its own part. Two licences per crate to explain.
- **Apache-2.0, as `mbrigl/opamp-fleet`.** One licence across the maintainer's shared crates. It
  differs from this project's MIT and asks for a `NOTICE` in each binary that ships it.
- **No notice in the crate; the root file serves.** Holds while the crate stays in this
  repository. A consumer's build of the crate and the move to a repository of its own would lose
  it.

## Sources / Prior art

- The Cargo Book, "Specifying Dependencies", git dependencies and their `rev` and `tag` keys,
  <https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html>.
- `Cargo.toml`, `deny.toml`, `LICENSE`, `THIRD-PARTY-NOTICES.md`, `docs/reference/README.md` (the
  licences of the PHP project), `crates/proto-snmp/NOTICE.md`, and the markers `Mirrors im-edge/`
  under `crates/`.
- `mbrigl/opamp-fleet` at `a372de81`: `crates/hivevm-pki/Cargo.toml` and
  `crates/hivevm-tls/Cargo.toml`.
- The GitHub API, `GET /repos/im-edge/<repo>/license` for the five repositories, 2026-12-22.
- The MIT License, <https://opensource.org/license/mit>: the notice is kept in all copies or
  substantial portions.
- OPS-protocol-crates-here-under-mit, and the *Consequences* of OPS-async-snmp-from-its-release on
  its clause 3.
- Ticket 02 of the design revision of 2026-12-30, which lists the clauses that decide on the copy.

## Consequences

- Positive: each change of a crate is one change in one repository, held by the node's tests.
- Positive: the move to a repository of its own waits for a real consumer and its needs.
- Positive: a protocol crate can leave the repository without losing a notice.
- Positive: no clause of this decision names the copy of async-snmp or its patch.
- Negative / trade-offs: the discovery solution takes the crates from a repository that holds the
  whole node, and its `deny.toml` must allow that repository as a git source.
- Negative / trade-offs: a consumer pinned to a commit receives no fix until it moves the pin.
- Negative / trade-offs: no consumer takes the crates by version before the move, though nothing
  in the build bars their publication now.
- Negative / trade-offs: the notices exist twice, in the crate and at the root, and a change to one
  must reach the other.
- Follow-ups: the move to a repository of its own, its CI, and the releases of the crates.

## Enforcement

Tests in `crates/imedge-node/tests/architecture.rs` read `cargo metadata` and each protocol crate.
They fail in these cases (clauses 1 to 3 and 6 to 8):

- a protocol crate is no member of this workspace;
- a protocol crate may be published;
- a protocol crate lacks `LICENSE` or `README.md` beside its manifest;
- the crate's manifest declares a licence other than `MIT`;
- `LICENSE` or `NOTICE.md` is missing;
- a source file carries a `Mirrors im-edge/` or `Derived from im-edge/` marker whose repository
  the `NOTICE.md` does not name.

These tests cite this ADR with `Verifies:`:
`the_protocol_crates_depend_on_no_crate_of_the_core_or_icinga`,
`a_protocol_crate_on_the_core_or_icinga_or_outside_the_workspace_is_found`,
`each_protocol_crate_carries_its_licence_and_notices`, and
`a_protocol_crate_without_its_licence_or_notices_is_found`.

**Not mechanically decidable:** clauses 4 and 5 concern repositories other than this one.
The maintainer holds them when the discovery solution first depends on a protocol crate. The
review of the change holds the rest:

- clause 9;
- the third bullet of clause 7;
- an item that lost its marker in a move.
