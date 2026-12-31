# The release check of async-snmp misses two forms of a patch entry

**Observed.** Ticket 01 of the revision of 2026-12-30 made `async_snmp_patched` of
`crates/imedge-node/tests/architecture.rs` read `Cargo.toml` with the `toml` crate. It finds the
key `async-snmp` under `[patch.crates-io]` in any form TOML allows. Its hand-off names two patch
entries it still does not find:

- a patch under another key that names the crate by `package = "async-snmp"`;
- a patch under `[patch."https://github.com/rust-lang/crates.io-index"]`, the registry's URL in
  place of its name `crates-io`.

The shared review of that branch left both out of the ticket, since they are other entries, not
other key forms of the same entry.

**Where.** `async_snmp_patched` and the table of cases of
`a_copy_a_patch_or_an_older_release_of_async_snmp_is_found`, in
`crates/imedge-node/tests/architecture.rs`. Its second caller, `package_violations`, which holds
that no protocol crate may be published while async-snmp is patched, misses the same two forms.

**What decides it.** OPS-async-snmp-from-its-release §2 forbids a patch entry of async-snmp. A
patch in force also changes the source that `Cargo.lock` names for async-snmp, so the check of
OPS-async-snmp-from-its-release §1 catches it already. Only an entry that cargo does not apply
escapes both. Whether such an entry is worth two more cases is the maintainer's to decide.
