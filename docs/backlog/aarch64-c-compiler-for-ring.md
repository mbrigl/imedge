# The aarch64 release build has no C compiler for ring

**Observed.** The release binary for `aarch64-unknown-linux-musl` links with `rust-lld`
(`.cargo/config.toml`) and needs no C toolchain while no crate compiles C. `ring`, which the peer
links bring, compiles C through `cc`, which looks for `aarch64-linux-musl-gcc`; the Dev Container
and the runner image have none, so `scripts/check-build.sh` fails on the aarch64 build once `ring`
joins. A cross C compiler, such as `clang` with `--target`, or the Debian package
`gcc-aarch64-linux-gnu`, and `CC_aarch64_unknown_linux_musl` are needed, which
OPS-rust-devcontainer-image §2 does not list yet.

**Where.** `scripts/check-build.sh` (static release step), `.cargo/config.toml`,
`.devcontainer/devcontainer.json`, the job `build` of `.github/workflows/checks.yml`.
