# OPS-hub-link-crates-chosen: The hub link has crates chosen of its own

- **Status:** 🟢 accepted
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the crate `imedge-link`, the adapters `imedge-adapter-hub-link` and `imedge-adapter-node-link`, their dependencies, and deny.toml

## Context

[API-hub-node-protocol](API-hub-node-protocol.md) gives the Rust hub and Rust edge nodes a protocol
of their own. It names Protocol Buffers through `prost`, a schema compiled by `protox`, credentials
sealed with HPKE (RFC 9180), a 4-byte length prefix, and TLS 1.3 through `tokio-rustls` on `ring`.
Its follow-ups say that these crates join the choice of crates per port.

[OPS-crates-chosen-per-port](OPS-crates-chosen-per-port.md) chooses one crate for each port and does
not name the hub link.
[OPS-crates-chosen-per-port §8](OPS-crates-chosen-per-port.md) chooses `tokio-rustls` and a
netstring codec for peer links. The glossary defines a peer link as the mTLS connection that
carries JSON-RPC over netstrings: the link of the PHP mesh.
The hub link is a new port, not a peer link.

An accepted ADR is immutable
([NUC-decisions-are-proposed-then-accepted §6](NUC-decisions-are-proposed-then-accepted.md)). A
project changes one only by superseding it
([NUC-adrs-are-named-by-category §4](NUC-adrs-are-named-by-category.md)). This ADR changes no clause
of OPS-crates-chosen-per-port: it adds the crates of one more port beside it. So it is a new ADR,
and it supersedes nothing.

Q-2 and [SEC-no-system-libraries](SEC-no-system-libraries.md) bound the choice. Only `ring` and
`libsqlite3-sys` may compile C, and no crate may link a system library. `prost-build` calls the
system tool `protoc` unless another compiler hands it the descriptors. The maintainer accepted on
2026-11-30 that `hpke` has had no paid audit.

A scratch crate checked the set on 2026-11-30 outside the workspace. It held `prost` 0.14.6,
`prost-build` 0.14.6, `protox` 0.10.0, `hpke` 0.15.2, `tokio-util` 0.7.20, and `tokio-rustls`
0.26.6.

- It built a `.proto` file through `protox` and `prost-build` with no `protoc` on the path and
  `PROTOC` set to a missing file.
- It sealed and opened a secret with DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, and AES-256-GCM.
- `cargo tree -i cc` over all targets listed `ring` alone.
- No crate of the tree depends on `openssl-sys`, `aws-lc-sys`, `cmake`, `bindgen`, or `pkg-config`.
- `cargo deny check` with the project's deny.toml passed advisories, bans, and sources.
- It failed licenses on `foldhash` 0.1.5 under Zlib. `prost-build` pulls `foldhash` at build time
  through `petgraph` and `hashbrown`.

## Decision

We will build the hub link on `prost`, `protox`, `hpke`, the length-delimited codec of
`tokio-util`, and `tokio-rustls` on `ring`, each wrapped behind the ports of the hub link.

1. The crate `imedge-link` must encode and decode the messages of the hub link with `prost` 0.14.
2. The build script of `imedge-link` must compile the `.proto` files with `protox` 0.10.
   - It must hand the descriptors to `prost-build` 0.14 through `Config::compile_fds`.
   - The build must not call `protoc` and must not need it on the path.
3. `imedge-link` must seal and open credentials with `hpke` 0.15.
   - It must turn the default features of `hpke` off.
   - It must turn on `alloc`, `nistp`, and `aes`, and may turn on `getrandom`.
   - It must use the suite of API-hub-node-protocol: DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, and
     AES-256-GCM.
4. `imedge-link` must frame the hub link with `LengthDelimitedCodec` of `tokio-util` 0.7, feature
   `codec`.
   - The codec must use a 4-byte big-endian length.
   - The codec must set its maximum frame length to 64 MiB.
5. Both adapters must run TLS through `tokio-rustls` 0.26 on `rustls` with the `ring` provider.
6. The ports of the hub link must not name a type of `prost`, `hpke`, `tokio-util`, or
   `tokio-rustls`.
7. deny.toml must allow the Zlib licence for `foldhash` alone, as an exception like the one for
   `subtle`.
8. None of these crates may compile C or link a system library. SEC-no-system-libraries stands
   unchanged.

**Out of scope:**

- the crates of peer links, which OPS-crates-chosen-per-port §8 keeps choosing;
- credentials at rest, which OPS-crates-chosen-per-port §10 keeps choosing;
- the protocol, its messages, and its rules, which API-hub-node-protocol decides.

## Latitude

- A crate pinned here may move to a newer version without an ADR, as long as clauses 2, 3, and 8
  hold. This choice needs no catalogue entry.

## Alternatives considered

- **Supersede OPS-crates-chosen-per-port with a list that names the hub link.** It would restate
  eleven clauses that do not change, only to add one port. Nothing in the hub link contradicts a
  clause there, so supersession buys nothing.
- **`prost-build` with `protoc`.** `protoc` is a C++ program from the system or the Dev Container.
  The build would depend on a system tool, against the aim of Q-2 and SEC-no-system-libraries.
- **`protoc-bin-vendored`.** It ships prebuilt `protoc` binaries in the crate. The build would run
  a foreign binary that no review of Rust source covers.
- **HPKE from the RustCrypto primitives by hand (`p256`, `hkdf`, `aes-gcm`).** The project would
  compose RFC 9180 itself. That is new cryptographic code with no outside review at all. `hpke`
  passes the test vectors of RFC 9180 and has had an internal review by Cloudflare.
- **The HPKE of `rustls`.** `rustls` 0.23 offers HPKE only through the `aws-lc-rs` provider, and
  SEC-no-system-libraries bans `aws-lc-rs`.
- **The netstring codec of the peer link.** API-hub-node-protocol rejected netstring framing for the
  hub link.

## Sources / Prior art

- [`prost` 0.14.6 on docs.rs](https://docs.rs/crate/prost/0.14.6), released 2026-11-12, repository
  tokio-rs/prost.
- [`prost-build` 0.14.6 on docs.rs](https://docs.rs/crate/prost-build/0.14.6) and
  [`Config`](https://docs.rs/prost-build/0.14.6/prost_build/struct.Config.html): `protoc` from the
  path or `PROTOC`, unless `compile_fds` gets the descriptors.
- [`protox` 0.10.0 on docs.rs](https://docs.rs/crate/protox/0.10.0), released 2026-10-07: a protobuf
  compiler in Rust.
- [`hpke` 0.15.2 features on docs.rs](https://docs.rs/crate/hpke/0.15.2/features), released
  2026-11-26: `nistp` for P-256, `aes` for AES-GCM, `getrandom` for the system RNG.
- [`hpke`, audit history](https://github.com/rozbb/rust-hpke#audit-history): no paid audit; an
  internal review by Cloudflare of version 0.8.
- The codec of `tokio-util` 0.7.20,
  [`length_delimited`](https://docs.rs/tokio-util/0.7.20/tokio_util/codec/length_delimited/):
  a 4-byte big-endian length and an 8 MiB maximum by default.
- [`tokio-rustls` 0.26.6 on docs.rs](https://docs.rs/crate/tokio-rustls/0.26.6).
- `rustls` 0.23 offers HPKE in the
  [`aws-lc-rs` provider](https://docs.rs/rustls/0.23.46/rustls/crypto/aws_lc_rs/hpke/index.html);
  the `ring` provider has none.
- [RustSec, advisories for `prost`](https://rustsec.org/packages/prost.html): only
  [RUSTSEC-2020-0002](https://rustsec.org/advisories/RUSTSEC-2020-0002.html), fixed long before
  0.14. RustSec lists no advisory for `prost-build`, `protox`, `hpke`, `tokio-util`, or `foldhash`.
- The crates.io API on 2026-11-30 for the versions and release dates above.

## Consequences

- Positive:
  - The build of the hub link needs no system tool and no C compiler beyond the one `ring` needs.
  - The gates of SEC-no-system-libraries hold the new crates with no change to them.
  - `prost`, `tokio-util`, and `tokio-rustls` belong to the tokio and rustls projects and are
    widely used.
- Negative / trade-offs:
  - `hpke` has had no paid audit. The maintainer accepted that on 2026-11-30.
  - `hpke` is maintained by one author.
  - `protox` is maintained by one author and has far fewer users than `prost`.
  - The feature `nistp` of `hpke` also pulls `p384` and `p521`.
  - `prost-build` brings a build-time tree: `petgraph`, `hashbrown`, `foldhash`, `prettyplease`,
    and the parsers of `protox`.
  - deny.toml gains a licence exception for `foldhash`.
- Follow-ups:
  - The first ticket that adds `imedge-link` adds the crates to Cargo.toml and the `foldhash`
    exception to deny.toml.
  - The same ticket sets `PROTOC` to a missing file in `scripts/check-build.sh`.
  - The crate evaluation gains the hub link.

## Enforcement

- `cargo deny check` fails on a banned crate and on a licence deny.toml does not allow.
- The check `only_ring_compiles_c` of `scripts/check-build.sh` fails when `cargo tree -i cc` lists
  a crate that [SEC-no-system-libraries](SEC-no-system-libraries.md) does not allow.
- `scripts/check-build.sh` must build the workspace with `PROTOC` set to a missing file. A build
  script that calls `protoc` then fails, whether or not the runner has `protoc` on its path.
- The test of 64 MiB frames that API-hub-node-protocol names holds the maximum frame length.

**Not mechanically decidable:** the choice of a crate, its features, and that no port names a type
of these crates are review, as in OPS-crates-chosen-per-port.
