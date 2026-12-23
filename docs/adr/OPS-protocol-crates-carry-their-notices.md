# OPS-protocol-crates-carry-their-notices: Each protocol crate is MIT-licensed and carries the notices of what it rests on

- **Status:** 🟢 accepted
- **Date:** 2026-12-23
- **Deciders:** Project maintainer
- **Applies to:** the `LICENSE`, `NOTICE.md`, and `license` field of each protocol crate, and `THIRD-PARTY-NOTICES.md` where it names them

## Context

A protocol crate leaves this repository's tree when a consumer builds it, and, after the move of
[OPS-protocol-crates-start-here](OPS-protocol-crates-start-here.md), in a
repository of its own. `THIRD-PARTY-NOTICES.md` at the root of this repository does not travel
with it. The licence notices it needs have to stand in the crate.

At `ee33bbdd`:

- `LICENSE` is the MIT License with the line `Copyright (c) 2026 Maintainer`, which names no
  holder.
- `THIRD-PARTY-NOTICES.md` holds the MIT text of the PHP repositories of im-edge with the holder
  "the copyright holders of im-edge/node, ... and im-edge/tcp-feature". The repositories carry no
  licence file and no copyright line (GitHub's licence API answers 404 for all five on
  2026-12-22). Their `packaging/rh.spec` declares `License: MIT` and names a packager. On
  2026-11-29 the maintainer settled MIT, and that the notices name no person as holder.
- What the protocols rest on:
  - `imedge-adapter-tcp/src/lib.rs` mirrors `im-edge/tcp-feature@c069774`, the attempts of
    `tcp.check`; its test data under `tests/golden/` carry a `NOTICE.md`.
  - `imedge-app/src/discovery.rs` mirrors `im-edge/snmp-feature@e264775`, the burst, pause, and
    tail of a sweep; the sweep itself is in the SNMP adapter.
  - `imedge-domain/src/discovery.rs` mirrors `im-edge/node@65f829b`, the seed format; it stays in
    the domain.
  - async-snmp is MIT or Apache-2.0 (`vendor/NOTICE.md`).
- `THIRD-PARTY-NOTICES.md` says that a `Mirrors` item rebuilds a format or a method in own words
  and copies no file; a `Derived from` item is redistributed under the MIT licence of im-edge.

## Decision

We will license each protocol crate under MIT and give it a `NOTICE.md` of what it rests on.

1. Each protocol crate must declare `license = "MIT"` and carry the text of this project's
   `LICENSE`.
2. Each protocol crate must carry a `NOTICE.md`.
   - It must name each item of the crate that mirrors or derives from a repository of im-edge,
     with the repository and the commit.
   - Where an item derives from such a repository, it must hold that repository's licence text
     with the holder as `THIRD-PARTY-NOTICES.md` writes it.
   - It must name the licences of the crate's own vendored or patched dependencies, async-snmp
     among them.
3. An item moved into a protocol crate must keep its `Mirrors` or `Derived from` marker.
4. `THIRD-PARTY-NOTICES.md` must point to the `NOTICE.md` of each protocol crate.

**Out of scope:** the holder named in `LICENSE`; whether the notices of im-edge name a person; the
licence of the discovery solution.

## Latitude

None.

## Alternatives considered

- **MIT OR Apache-2.0.** The custom of Rust crates, and it fits `mbrigl/opamp-fleet` under
  Apache-2.0 too. Content derived from im-edge is MIT alone, so a crate holding such content
  could offer Apache-2.0 only for its own part. Two licences per crate to explain.
- **Apache-2.0, as `mbrigl/opamp-fleet`.** One licence across the maintainer's shared crates. It
  differs from this project's MIT and asks for a `NOTICE` in each binary that ships it.
- **No notice in the crate; the root file serves.** Holds while the crate stays in this
  repository. A consumer's build of the crate and the move to a repository of its own would lose
  it.

## Sources / Prior art

- `LICENSE`, `THIRD-PARTY-NOTICES.md`, `docs/reference/README.md` (the licences of the PHP
  project), `vendor/NOTICE.md`, and the markers `Mirrors im-edge/` under `crates/` at `ee33bbdd`.
- The GitHub API, `GET /repos/im-edge/<repo>/license` for the five repositories, 2026-12-22.
- The MIT License, <https://opensource.org/license/mit>: the notice is kept in all copies or
  substantial portions.

## Consequences

- Positive: a protocol crate can leave the repository without losing a notice.
- Negative / trade-offs: the notices exist twice, in the crate and at the root, and a change to one
  must reach the other.
- Follow-ups: the holder of this project's `LICENSE`, which reads `Maintainer`, and with it the
  `LICENSE` of each protocol crate.

## Enforcement

A test in `crates/imedge-node/tests/architecture.rs` reads each protocol crate. It fails in
these cases (clauses 1 to 3):

- the crate's manifest declares a licence other than `MIT`;
- `LICENSE` or `NOTICE.md` is missing;
- a source file carries a `Mirrors im-edge/` or `Derived from im-edge/` marker whose repository
  the `NOTICE.md` does not name.

It cites this ADR with `Verifies:`.

**Not mechanically decidable:** clause 4, and an item that lost its marker in the move. The
review of each slice holds them.
