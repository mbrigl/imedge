# Three accepted ADRs state facts the code no longer has

**Observed.** The normalization of 2026-12-23 carried these facts unchanged, and its hand-off
named them as stale. An accepted ADR is not rewritten outside a normalization
([NUC-decisions-are-proposed-then-accepted §6](../adr/NUC-decisions-are-proposed-then-accepted.md)),
and none of them changes a decision, so the maintainer decided on 2026-12-23 that they wait here for
the next normalization instead of a supersession each:

- [API-icinga-via-compat-adapter §2](../adr/API-icinga-via-compat-adapter.md) names `StreamId` of
  `imedge-domain`. It is defined in `imedge-wire` (`crates/imedge-wire/src/stream_id.rs`).
- [OPS-async-snmp-vendored-and-patched §7](../adr/OPS-async-snmp-vendored-and-patched.md) and its
  *Applies to* bind the rule on `SO_REUSEADDR` and `SO_REUSEPORT` to the UDP sockets of
  `imedge-adapter-snmp`. The client's sockets and the sweep's socket are bound in `proto-snmp` now
  (`crates/proto-snmp/src/lib.rs`, `crates/proto-snmp/src/sweep.rs`); only the trap socket is still
  bound in `imedge-adapter-snmp` (`crates/imedge-adapter-snmp/src/traps.rs`).
- [SEC-no-system-libraries §5](../adr/SEC-no-system-libraries.md) lists the crates cargo-deny bans,
  without `mysqlclient-sys`, which `deny.toml` bans as well, citing this ADR.

**Where.** The three ADRs above, `crates/imedge-wire/src/stream_id.rs`, `crates/proto-snmp/src/`,
`crates/imedge-adapter-snmp/src/traps.rs`, and `deny.toml`.

**Next.** The next normalization restates the three clauses to the code: `StreamId` of
`imedge-wire`; clause 7 over every UDP socket that `proto-snmp` or `imedge-adapter-snmp` binds or
takes; `mysqlclient-sys` in the list of clause 5. Should one of them be needed sooner, supersede
its ADR through `propose-adr` instead.
