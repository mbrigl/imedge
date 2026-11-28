# The build gates refuse libsqlite3-sys, which SEC-no-system-libraries allows

**Observed.** [SEC-no-system-libraries §2](../adr/SEC-no-system-libraries.md) lets `ring` and
`libsqlite3-sys` compile C code, and
[SEC-no-system-libraries §3](../adr/SEC-no-system-libraries.md) has `libsqlite3-sys` compile the
SQLite source it bundles. The gates are narrower: `deny.toml` bans `libsqlite3-sys`, and the step
`only_ring_compiles_c` of `scripts/check-build.sh` lets only `ring` depend on `cc`. No crate of
step 1 needs SQLite, and a gate for the bundled source that no crate exercises would go untested,
so the narrowing stays until the hub needs SQLite
([DAT-central-store-own-schema](../adr/DAT-central-store-own-schema.md), ticket 14 of
`docs/plan/rust-migration/`). Ticket 14 adds rusqlite and fails both gates. Found by the
whole-branch review of the documents of 2026-11-27 (should-fix 1).

**Where.** `deny.toml` (`[bans]`), `scripts/check-build.sh` (`only_ring_compiles_c`), and
`docs/ARCHITECTURE.md` (the build script). The change that lifts it removes the ban, lets
`libsqlite3-sys` depend on `cc`, and fails the build when `libsqlite3-sys` is built without its
feature `bundled`, with a self-test case for each in `scripts/test-check-build.sh`.
