# No check keeps a feature `testing` out of the release builds

**Observed.** Ticket 08 of `docs/plan/backlog-defects-hygiene/` moved the hooks for tests behind a
feature `testing` of their crate. Eleven crates now have one: `imedge-app`, `imedge-domain`, and
the adapters compat, icinga, php-hub, php-mysql, pki, rrd, snmp, sqlite, and store. On 2026-12-12
a manual run of `cargo tree --locked --target <t> -e features,normal,build -p <pkg> -i <crate>`
for both musl targets, for `imedge-node`, `imedge-hub`, `imedge-hub --features mysql`, and
`imedge-adapter-php-hub`, showed no `testing` in any release build.

That run is not a check. A `[features]` entry of a release crate that enables
`<crate>/testing` passes every step of `scripts/check-all.sh`. The review of ticket 08 showed
this with the hub's feature `mysql` gaining `imedge-adapter-sqlite/testing`. The same held before
the ticket for pki and store. Today a gate of `testing` only adds an item, so such a build would
expose test hooks, such as `credential_key`'s key id, but behave alike.

**Where.** `scripts/check-build.sh` (the gate on `cargo tree` for the feature `mysql` is the
pattern), the `[features]` of `crates/imedge-node/Cargo.toml` and
`crates/imedge-hub/Cargo.toml`, the crates with a feature `testing`.

**Next.** Add a gate on `cargo tree` with normal and build edges alone that fails where a release
build of a composition crate turns on a feature `testing`, with a self-test case.
