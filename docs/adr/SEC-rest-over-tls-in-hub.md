# SEC-rest-over-tls-in-hub: The hub serves its REST interface over TLS itself, plain HTTP on a loopback address alone

- **Status:** 🟢 accepted
- **Date:** 2026-12-02
- **Deciders:** Project maintainer
- **Applies to:** the listener of the REST interface, the section `[rest]` of the hub's configuration, its certificate and key, and the TLS of the REST adapter

## Context

[SEC-rest-tokens-per-tenant](SEC-rest-tokens-per-tenant.md) authenticates a REST client by a
bearer token bound to one tenant. Whoever reads a token on the wire reads that tenant's data.
The threats of the specification name a REST client of another tenant, and G-7 asks that no
client sees data of another tenant. Neither ADR of the REST interface decides its transport.
The first build of the interface spoke plain HTTP on any address of `[rest] listen`; its review
named that as a gap, since one setting made the threat real.

A bearer token over plain HTTP is exposed to everyone on the path. RFC 6750 asks that bearer
tokens travel over TLS only. The hub already carries rustls on `ring` for its hub link
([SEC-no-system-libraries §4](SEC-no-system-libraries.md),
[OPS-crates-chosen-per-port §8](OPS-crates-chosen-per-port.md)), and the export to ClickHouse sets
the same rule for its own URL
([DAT-icinga-measurements-optionally-to-clickhouse §5](DAT-icinga-measurements-optionally-to-clickhouse.md)).
The maintainer decided on 2026-12-02 that the hub serves HTTPS itself.

## Decision

We will serve the REST interface over TLS in the hub itself, and allow plain HTTP only on a
loopback address.

1. The hub must serve HTTPS on `[rest] listen` when `[rest]` names a certificate and a key.
2. The certificate and the key must come from the files that `[rest] certificate` and
   `[rest] key` name. The hub's CA may issue that certificate.
3. The REST adapter must use rustls on `ring` through `tokio-rustls`, as the hub link does.
4. The hub may serve plain HTTP only where `[rest] listen` is a loopback address.
5. The hub must refuse to start on a `[rest] listen` beyond the loopback without a certificate
   and a key. Its error must name the setting.
6. The hub must refuse to start when `[rest]` names only one of a certificate and a key.

**Out of scope:**

- client certificates on the REST interface;
- the renewal of the certificate while the hub runs;
- a proxy in front of the hub. An operator may still put a proxy in front
of a loopback listener.

## Latitude

None.

## Alternatives considered

- **Plain HTTP with a proxy that ends TLS** — the first build's comment. A proxy is one more
  component per installation, and nothing in the hub enforces it.
- **Refuse a non-loopback address until a later decision** — closes the gap and leaves remote
  clients such as Grafana without a way in.
- **Plain HTTP on any address, the risk documented** — a comment in the configuration is no
  control. One setting exposes every token.
- **TLS on every address, loopback included** — a local proxy or a test on the host gains nothing
  from TLS and would need a certificate.

## Sources / Prior art

- [RFC 6750, bearer token usage, section 5](https://www.rfc-editor.org/rfc/rfc6750#section-5)
- [rustls](https://docs.rs/rustls), [tokio-rustls](https://docs.rs/tokio-rustls)
- The same rule for the hub's outgoing HTTP:
  [DAT-icinga-measurements-optionally-to-clickhouse §5](DAT-icinga-measurements-optionally-to-clickhouse.md).

## Consequences

- Positive: a token leaves the host only inside TLS. No new crate enters the build.
- Negative / trade-offs: an operator must provide a certificate and a key for a remote listener.
  A client must trust the certificate's issuer.
- Follow-ups: issuing the REST certificate from the hub's CA; reloading a renewed certificate
  without a restart.

## Enforcement

Tests of the hub cite this ADR with `Verifies:`. They assert:

- a client reads the REST interface over TLS with a certificate of a test CA;
- the hub refuses a non-loopback `[rest] listen` without a certificate and a key, naming the
  setting;
- the hub accepts plain HTTP on a loopback address;
- the hub refuses a `[rest]` that names only a certificate or only a key.
