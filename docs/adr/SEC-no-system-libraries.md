# SEC-no-system-libraries: Rust before C, and no system libraries

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** every dependency in Cargo.toml and Cargo.lock

## Context

Q-2 asks for static builds without system libraries. The decision of 18 November 2026 allows C code
that is compiled into the binary, and prefers Rust implementations where they are ready for
production. For TLS no pure Rust provider is ready: rustls-rustcrypto is marked not for production,
and Graviola is very new ([crate evaluation](../reference/de/zielarchitektur.md)).

## Decision

We will prefer pure Rust crates and allow C compiled into the binary only where no production-ready
Rust crate exists.

1. No crate may link a system library.
2. `ring` is the only crate that may compile C code.
3. `ring` is the only TLS crypto provider of rustls in the build.
4. cargo-deny bans `openssl`, `openssl-sys`, `native-tls`, `aws-lc-rs`, `aws-lc-sys`, `zstd-sys`,
   `libsqlite3-sys`, `snmptools`, and `rrd`.
5. Every new crate that compiles C needs a new ADR that supersedes this one.

**Out of scope:** FIPS; a FIPS requirement supersedes this ADR with one that allows aws-lc-rs.

## Latitude

- When rustls-graviola becomes production-ready, a new ADR moves TLS to it and removes `ring`.

## Alternatives considered

- **aws-lc-rs** — needs only a C/C++ compiler on Linux, but is a complete C library; prefer the
  smaller C share of `ring`.
- **rustls-rustcrypto** — its project marks it not for production.

## Sources / Prior art

- [Crate evaluation, section 9](../reference/de/zielarchitektur.md)
- [rustls crypto providers](https://docs.rs/rustls/latest/rustls/)

## Consequences

- Positive: static musl binaries for RHEL 8 and 9 on x86_64 and aarch64.
- Negative / trade-offs: crates whose defaults pull aws-lc-rs, such as reqwest, need their features
  set by hand.
- Follow-ups: the move to a pure Rust TLS provider.

## Enforcement

`cargo deny check` fails on a banned crate. The build script fails when `cargo tree -i cc` lists a
crate other than `ring`, and when `ldd` finds a shared library in a release binary.
