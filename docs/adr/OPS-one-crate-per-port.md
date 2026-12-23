# OPS-one-crate-per-port: Each port, those of the hub link included, has one chosen crate

- **Status:** 🟢 accepted
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the adapter crates and their dependencies, the crate `imedge-link`, the adapters `imedge-adapter-hub-link` and `imedge-adapter-node-link`, their dependencies, and `deny.toml`

## Context

The crate evaluation compared candidates for each port by maturity, licence, tokio support, and
system libraries ([crate evaluation](../reference/de/zielarchitektur.md)).

[API-hub-link-protocol](API-hub-link-protocol.md) gives the Rust hub and Rust edge nodes a protocol
of their own. It names Protocol Buffers through `prost`, a schema compiled by `protox`, credentials
sealed with HPKE (RFC 9180), a 4-byte length prefix, and TLS 1.3 through `tokio-rustls` on `ring`.
The glossary defines a peer link as the mTLS connection of the PHP mesh that carries JSON-RPC over
netstrings. The hub link is a port of its own, not a peer link.

Q-2 and [SEC-no-system-libraries](SEC-no-system-libraries.md) bound the choice. Only `ring` and
`libsqlite3-sys` may compile C, and no crate may link a system library. `prost-build` calls the
system tool `protoc` unless another compiler hands it the descriptors. The maintainer accepted on
2026-11-30 that `hpke` has had no paid audit.

A scratch crate checked the set of the hub link on 2026-11-30 outside the workspace. It held
`prost` 0.14.6, `prost-build` 0.14.6, `protox` 0.10.0, `hpke` 0.15.2, `tokio-util` 0.7.20, and
`tokio-rustls` 0.26.6.

- It built a `.proto` file through `protox` and `prost-build` with no `protoc` on the path and
  `PROTOC` set to a missing file.
- It sealed and opened a secret with DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, and AES-256-GCM.
- `cargo tree -i cc` over all targets listed `ring` alone.
- No crate of the tree depends on `openssl-sys`, `aws-lc-sys`, `cmake`, `bindgen`, or `pkg-config`.
- `cargo deny check` with the project's deny.toml passed advisories, bans, and sources.
- It failed licenses on `foldhash` 0.1.5 under Zlib. `prost-build` pulls `foldhash` at build time
  through `petgraph` and `hashbrown`.

## Decision

We will use one chosen crate for each port, the ports of the hub link included, and wrap it behind
that port.

**The ports of the node and the hub**

1. SNMP uses `async-snmp` with the RustCrypto backend, without its MIB and FIPS features.
2. The state store uses `redb`.
3. The central database uses `sqlx` with SQLite and its bundled source.
4. The import of a PHP hub and the MySQL mode of the hub reach MySQL through `sqlx` with MySQL and
   rustls on `ring`.
5. The metric store uses a client of the rrdcached protocol written in this project, and `rrdtool`
   as an external program for graphs.
6. HTTP clients use `reqwest` without default features and with rustls on `ring`.
7. The REST adapter uses `axum` and `utoipa`.
8. Peer links use `tokio-rustls` and a netstring codec on `tokio-util`.
9. Certificates use `x509-cert`, `p256`, and `x509-parser`.
10. Credentials at rest use `aes-gcm` or `chacha20poly1305` of RustCrypto.
11. Compression of change streams uses `lz4_flex`.

**The ports of the hub link**

The hub link builds on `prost`, `protox`, `hpke`, the length-delimited codec of `tokio-util`, and
`tokio-rustls` on `ring`. Its clauses change neither clause 8 nor clause 10.

12. The crate `imedge-link` must encode and decode the messages of the hub link with `prost` 0.14.
13. The build script of `imedge-link` must compile the `.proto` files with `protox` 0.10.
    - It must hand the descriptors to `prost-build` 0.14 through `Config::compile_fds`.
    - The build must not call `protoc` and must not need it on the path.
14. `imedge-link` must seal and open credentials with `hpke` 0.15.
    - It must turn the default features of `hpke` off.
    - It must turn on `alloc`, `nistp`, and `aes`, and may turn on `getrandom`.
    - It must use the suite of API-hub-link-protocol: DHKEM(P-256, HKDF-SHA256), HKDF-SHA256, and
      AES-256-GCM.
15. `imedge-link` must frame the hub link with `LengthDelimitedCodec` of `tokio-util` 0.7, feature
    `codec`.
    - The codec must use a 4-byte big-endian length.
    - The codec must set its maximum frame length to 64 MiB.
16. Both adapters of the hub link must run TLS through `tokio-rustls` 0.26 on `rustls` with the
    `ring` provider.
17. The ports of the hub link must not name a type of `prost`, `hpke`, `tokio-util`, or
    `tokio-rustls`.
18. deny.toml must allow the Zlib licence for `foldhash` alone, as an exception like the one for
    `subtle`.
19. None of the crates of the hub link may compile C or link a system library.
    SEC-no-system-libraries stands unchanged.

**Out of scope:**

- crates of further collectors; the plans that add them choose them;
- the protocol of the hub link, its messages, and its rules, which
  [API-hub-link-protocol](API-hub-link-protocol.md) decides.

## Latitude

- A crate pinned here may move to a newer version without an ADR. For the crates of the hub link,
  clauses 13, 14, and 19 must still hold. This choice needs no catalogue entry.

## Alternatives considered

- **snmp2** — its MIB support links net-snmp.
- **jsonrpsee** — has no netstring framing.
- **rrdcached-client** — small and little used; the protocol is simple.
- **A decision of its own for the hub link, beside the list of the other ports** — it changes no
  clause of the list either. One list names the crate of every port in one place, where a reader
  of a port finds it.
- **`prost-build` with `protoc`** — `protoc` is a C++ program from the system or the Dev
  Container. The build would depend on a system tool, against the aim of Q-2 and
  SEC-no-system-libraries.
- **`protoc-bin-vendored`** — it ships prebuilt `protoc` binaries in the crate. The build would
  run a foreign binary that no review of Rust source covers.
- **HPKE from the RustCrypto primitives by hand (`p256`, `hkdf`, `aes-gcm`)** — the project would
  compose RFC 9180 itself. That is new cryptographic code with no outside review at all. `hpke`
  passes the test vectors of RFC 9180 and has had an internal review by Cloudflare.
- **The HPKE of `rustls`** — `rustls` 0.23 offers HPKE only through the `aws-lc-rs` provider, and
  SEC-no-system-libraries bans `aws-lc-rs`.
- **The netstring codec of the peer link for the hub link** — API-hub-link-protocol rejected
  netstring framing for the hub link.

## Sources / Prior art

- [Crate evaluation, sections 9 and 10](../reference/de/zielarchitektur.md)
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
  - Every adapter has a known basis.
  - The build of the hub link needs no system tool and no C compiler beyond the one `ring` needs.
  - The gates of SEC-no-system-libraries hold the crates of the hub link with no change to them.
  - `prost`, `tokio-util`, and `tokio-rustls` belong to the tokio and rustls projects and are
    widely used.
- Negative / trade-offs:
  - `async-snmp` is before 1.0.
  - `hpke` has had no paid audit. The maintainer accepted that on 2026-11-30.
  - `hpke` is maintained by one author.
  - `protox` is maintained by one author and has far fewer users than `prost`.
  - The feature `nistp` of `hpke` also pulls `p384` and `p521`.
  - `prost-build` brings a build-time tree: `petgraph`, `hashbrown`, `foldhash`, `prettyplease`,
    and the parsers of `protox`.
  - deny.toml carries a licence exception for `foldhash`.
- Follow-ups: the crate evaluation gains the hub link.

## Enforcement

- `cargo deny check` fails on a banned crate and on a licence deny.toml does not allow.
- The check `only_ring_compiles_c` of `scripts/check-build.sh` fails when `cargo tree -i cc` lists
  a crate that [SEC-no-system-libraries](SEC-no-system-libraries.md) does not allow.
- `scripts/check-build.sh` must build the workspace with `PROTOC` set to a missing file. A build
  script that calls `protoc` then fails, whether or not the runner has `protoc` on its path.
- The test of 64 MiB frames that API-hub-link-protocol names holds the maximum frame length:
  `a_frame_over_64_mib_is_refused_once_its_length_arrives` in `crates/imedge-link/tests/contract.rs`
  and `a_frame_over_64_mib_ends_the_link_once_its_length_arrives` in
  `crates/imedge-hub/tests/hub_link.rs`.

These cite this ADR with `Verifies:`:

- `scripts/check-build.sh`;
- `the_adapter_trusts_the_configured_ca_alone` in
  `crates/imedge-adapter-clickhouse/tests/export.rs`;
- `the_receivers_write_what_icinga_2_checks` and
  `icinga_2_records_the_event_of_a_trap_on_the_service_of_its_host` in
  `crates/imedge-adapter-icinga/tests/icinga2.rs`;
- `the_receiver_reconnects_after_the_api_restarts_and_writes_no_event_twice`,
  `an_event_longer_than_the_bound_and_a_refused_stream_are_skipped_and_logged`, and
  `the_client_trusts_the_ca_it_is_given_alone_and_speaks_https_alone` in
  `crates/imedge-adapter-icinga/tests/stream.rs`;
- `an_edge_node_registers_by_uuid_and_name_and_a_known_one_stays` and
  `a_frame_over_64_mib_ends_the_link_once_its_length_arrives` in
  `crates/imedge-hub/tests/hub_link.rs`;
- `a_sealed_secret_opens_for_its_key_node_credential_generation_and_field_alone` and
  `a_recorded_sealed_secret_opens_with_the_key_of_its_seed` in `crates/imedge-link/src/lib.rs`;
- `the_golden_frames_of_version_1_decode_and_encode_back_unchanged`,
  `a_frame_over_64_mib_is_refused_once_its_length_arrives`, and
  `the_compiled_schema_keeps_every_released_version` in `crates/imedge-link/tests/contract.rs`;
- `the_node_links_to_the_hub_its_configuration_names_and_says_who_it_is` in
  `crates/imedge-node/tests/rust_hub_link.rs`.

**Not mechanically decidable:** the choice of a crate, its features, and that no port of the hub
link names a type of its crates (clause 17) are review. `cargo deny` holds the bans of
[SEC-no-system-libraries](SEC-no-system-libraries.md).
