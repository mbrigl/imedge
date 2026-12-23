# OPS-pki-stays-until-mesh-ends: imedge-adapter-pki stays, and hivevm-pki and hivevm-tls are weighed again when the mixed operation has ended

- **Status:** 🟢 accepted
- **Date:** 2026-12-23
- **Deciders:** Project maintainer
- **Applies to:** `crates/imedge-adapter-pki/` and its dependencies

## Context

The maintainer's sibling project `mbrigl/opamp-fleet` has a PKI of its own in `hivevm-pki` and
`hivevm-tls`. The question is whether `imedge-adapter-pki` gives way to them. Read at `a372de81`
of that repository and `ee33bbdd` of this one:

| Concern | `imedge-adapter-pki` | `hivevm-pki`, `hivevm-tls` |
| --- | --- | --- |
| TLS versions of a peer link | TLS 1.3 and 1.2 (`rustls::DEFAULT_VERSIONS`, `tls.rs` line 73); the PHP mesh needs 1.2 | TLS 1.3 alone (`PROTOCOL_VERSIONS`, `hivevm-tls/src/lib.rs` line 41) |
| Extended key usage of a node certificate | server and client in one certificate (`ca.rs` line 305) | one of client or server per leaf (`issue::leaf`, `hivevm-pki/src/issue.rs` lines 49 to 58) |
| Node identity | UUID as URI and DNS name, roles in an extension of their own (SEC-mtls-node-identity-roles) | names and extensions are the caller's |
| Port of this project | implements `VerifiedPeers`, depends on `imedge-app` (`peer::Roles`) | none |
| Crates | p256 and x509-cert of OPS-one-crate-per-port §9, which also names x509-parser; sha2 | rcgen, x509-parser, ring; ML-DSA and ML-KEM behind features |
| Source | this workspace | git only; not on crates.io (2026-12-22) |
| Licence | MIT | Apache-2.0 with a `NOTICE` |
| Lines under `src/` | about 3,300 | about 3,100 and 2,100 |

`deny.toml` denies unknown git sources (line 69). The PKI is not one of the protocols that the
protocol crates share: no monitored device speaks it.

## Decision

We will keep `imedge-adapter-pki`, and weigh `hivevm-pki` and `hivevm-tls` again when the mixed
operation has ended.

1. `imedge-adapter-pki` must stay the one crate of this project that makes keys, requests, and
   certificates and builds the TLS of peer links and the hub link.
2. No crate of this project may depend on `hivevm-pki` or `hivevm-tls` while this ADR is in force.
3. The maintainer must weigh the switch again, in a new ADR, once no edge node keeps a peer link
   to a PHP node.

**Out of scope:** post-quantum cryptography; the crates the discovery solution chooses.

## Latitude

None.

## Alternatives considered

- **Replace both now.** One PKI for the maintainer's projects, and ML-DSA within reach. The PHP
  mesh would lose TLS 1.2 (G-6). Node certificates would need a change of `issue::leaf` in
  another repository. rcgen would enter Cargo.lock beside the crates of
  [OPS-one-crate-per-port §9](OPS-one-crate-per-port.md). It would add features and change
  behaviour of the node, which keeps both unchanged.
- **Take `hivevm-tls` alone for the hub link.** The hub link already speaks TLS 1.3 alone
  (`tls.rs` lines 88 and 192). The gain is a shared provider and PEM readers. The loss is a git
  dependency, a second licence notice, and two TLS setups in one binary.
- **Extract `imedge-adapter-pki` into a neutral crate of its own.** It would follow the protocol
  crates. No second consumer has asked for it, and the discovery solution may take `hivevm-*`.

## Sources / Prior art

- `crates/imedge-adapter-pki/src/tls.rs`, `ca.rs`, and `Cargo.toml` at `ee33bbdd`.
- `crates/hivevm-pki/` and `crates/hivevm-tls/` of `mbrigl/opamp-fleet` at `a372de81`, and its
  `NOTICE`.
- The crates.io API, `GET /api/v1/crates/hivevm-pki` and `/hivevm-tls`, 2026-12-22.
- [SEC-mtls-node-identity-roles](SEC-mtls-node-identity-roles.md),
  [OPS-one-crate-per-port](OPS-one-crate-per-port.md).

## Consequences

- Positive: the mesh with PHP nodes and the node certificates keep working unchanged.
- Negative / trade-offs: the maintainer keeps two PKI crates in two projects for now.
- Follow-ups: at the end of the mixed operation, the comparison of this ADR again, with TLS 1.2
  then gone from the concerns.

## Enforcement

A test in `crates/imedge-node/tests/architecture.rs` reads `cargo metadata`. It fails when a crate
of this workspace depends on `hivevm-pki` or `hivevm-tls` (clause 2). It cites this ADR with
`Verifies:`.

**Not mechanically decidable:** clauses 1 and 3. The review of a change to the PKI holds clause 1,
and clause 3 waits for the end of the mixed operation.
