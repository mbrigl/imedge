# The guard on the edge's program may refuse a fresh build after a change of `Cargo.lock`

**Suspected, not measured.** The guard of the hub's tests, `edge_refusal` in
`crates/imedge-hub/tests/common/mod.rs`, refuses `target/debug/imedge` where the workspace's
`Cargo.toml` or `Cargo.lock`, or a source of an edge crate, has an mtime newer than the program.
Cargo links a fresh build of the edge to that path and keeps the mtime of the build that made it,
as ticket 06 of revision-2026-12-10 measured. A rebase onto a `main` whose `Cargo.lock` changed
only for a crate the edge does not use leaves `imedge-node` fresh: the program keeps its old mtime,
and the guard may refuse it on every run until a `cargo clean`. The same may hold for a touch of
those files without a change of content. The review of ticket 06 raised it.

**Where.** `crates/imedge-hub/tests/common/mod.rs` (`edge_refusal`), the step *Tests of each
role* of `scripts/check-build.sh` (`edge_program`).
