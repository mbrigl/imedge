# The release gate of check-build.sh misses the feature testing of the protocol crates

**Observed.** `no_test_hooks` of `scripts/check-build.sh` fails when a release build turns on the
feature `testing` of a crate of the workspace, as its header says. The convention *A hook for tests
stays out of the public API* of `docs/CONVENTIONS.md` puts such hooks behind that feature. It reads
the features from `cargo tree`, but its `sed` pattern keeps only the crates whose name starts with
`imedge-`. The protocol crates `proto-snmp` and `proto-tcp` are members of the workspace and have a
feature `testing` of their own. A release build that turned either on would pass the step, and the
gate would report "no release build turns on a feature testing". The one case of the self-test
`scripts/test-check-build.sh` turns on the feature of `imedge-adapter-sqlite`, so it cannot see the
gap.

**Where.** `scripts/check-build.sh`, `no_test_hooks` (the pattern near line 424);
`scripts/test-check-build.sh`, the case of `[build/testing:release]`;
`crates/proto-snmp/Cargo.toml` and `crates/proto-tcp/Cargo.toml`, the feature `testing`.

**Next.** Match every crate of the workspace, such as by the names `cargo metadata` lists as
members, and add a case of a protocol crate to the self-test that fails before the change.
