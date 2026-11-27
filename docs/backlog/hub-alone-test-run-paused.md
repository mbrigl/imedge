# The test run of the hub feature alone is paused

**Observed.** Ticket 09 of the design revision of 2026-11-26 paused the run
`cargo test -p imedge-node --no-default-features --features hub` in `scripts/check-build.sh`. The
feature `hub` is empty (`hub = []`), and only `composition::built_roles()` reads it, so the run
tested the default build minus the edge. It took about 23 s of every check-all, warm, and found
one mistake since 2026-11-13: a test of ticket 21 that assumed the edge role. The convention "A
test that depends on the role checks what the build carries" in `docs/CONVENTIONS.md` paused with
it. The tests that already ask `built_roles()` keep doing so.

**Where.** `scripts/check-build.sh` (`role_tests`), `docs/CONVENTIONS.md`, `docs/ARCHITECTURE.md`
(*Build script*), `crates/imedge-node/Cargo.toml` (`[features]`).

**When it returns.** The change that puts the first adapter behind `cfg(feature = "hub")`
(ARC-roles-by-composition §5) must add `hub` to the roles of `role_tests` again, lift the pause of
the convention, and delete this entry.
