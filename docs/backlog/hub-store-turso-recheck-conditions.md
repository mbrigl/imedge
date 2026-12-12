# Turso is weighed again as the hub's store only once three conditions hold

**Observed.** On 2026-12-12 the maintainer asked for a fresh look at Turso and libSQL as the hub's
central store, against `DAT-central-store-own-schema` and `SEC-no-system-libraries`. The finding
was to keep SQLite through `sqlx` and the bundled `libsqlite3-sys`, and to try nothing now. These
were the facts at the time:

- `turso` 0.8.4 was the latest stable release, and 0.9.0-pre.9 the latest pre-release. The 1.0
  milestone was 64 % done.
- Open issues hit the clauses of DAT that are hard rules:
  - durability of every acknowledged commit (its section 19): #12939, #12940, #12245;
  - a consistent online backup through `VACUUM INTO` (its section 8): #11753.
- `secure_delete`, which the key rotation uses, was marked unsupported in Turso's `COMPAT.md`.
- Q-2 would not hold even with every feature turned off. `turso_core` always depends on `aegis`,
  which builds with `cc`, and on `libloading`.

libSQL is no candidate. It is a C fork that builds with `cc`, `cmake`, and `bindgen`, and its
vendor says new projects should start on Turso.

DAT's follow-up reads only "Turso at 1.0, weighed against Q-2 and this decision".

**Where.** `docs/adr/DAT-central-store-own-schema.md` (Follow-ups),
`docs/adr/SEC-no-system-libraries.md`, `scripts/check-build.sh` (the check that only `ring` and
`libsqlite3-sys` depend on `cc`), `crates/imedge-adapter-sqlite`.

**Next.** At the next design revision, sharpen DAT's follow-up so that Turso is weighed again
only when all three of these hold, or when the maintainer asks:

1. `turso` 1.0.0 is published on crates.io.
2. Both kinds of issue are closed, those on fsync and durability and those on `VACUUM INTO`, and
   `secure_delete` is no longer marked unsupported in `COMPAT.md`.
3. `turso_core` builds with `default-features = false` with no `cc` and no `libloading` in its
   tree.

The decision does not change, so no new ADR is needed.
