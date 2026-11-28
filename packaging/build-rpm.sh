#!/usr/bin/env bash
#
# Builds the RPM of the node for one architecture, x86_64 or aarch64, from the static release
# binaries of its musl target, the node and the comparison of the shadow operation, into
# target/rpm/. Needs rpmbuild, the toolchain of rust-toolchain.toml, and clang for the C code of
# ring on aarch64 (.cargo/config.toml). scripts/check-build.sh checks each binary built here for
# shared libraries (RELEASE_BINARIES there), and its self-test fails when the two lists differ.
#
# Usage:
#     packaging/build-rpm.sh [x86_64|aarch64]
# Exit code 0 when the RPM is built, 1 when a step fails, 2 on an unknown argument.

set -euo pipefail

arch="${1:-x86_64}"
case "$arch" in
  x86_64 | aarch64) ;;
  *)
    echo "build-rpm: unknown architecture '$arch'" \
      "— usage: packaging/build-rpm.sh [x86_64|aarch64]" >&2
    exit 2
    ;;
esac

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
target_dir="${CARGO_TARGET_DIR:-$root/target}"
export CC_aarch64_unknown_linux_musl="${CC_aarch64_unknown_linux_musl:-clang}"
cargo build --release --locked --target "$arch-unknown-linux-musl" -p imedge-node --bin imedge
cargo build --release --locked --target "$arch-unknown-linux-musl" -p imedge-adapter-php-hub \
  --bin imedge-shadow-compare
version="$(cargo metadata --format-version 1 --no-deps --locked \
  | sed -n 's/.*"name":"imedge-node","version":"\([^"]*\)".*/\1/p')"
rpmbuild -bb \
  --target "$arch-linux" \
  --define "_topdir $target_dir/rpm" \
  --define "_unitdir /usr/lib/systemd/system" \
  --define "_tmpfilesdir /usr/lib/tmpfiles.d" \
  --define "version $version" \
  --define "imedge_binary $target_dir/$arch-unknown-linux-musl/release/imedge" \
  --define "compare_binary $target_dir/$arch-unknown-linux-musl/release/imedge-shadow-compare" \
  --define "packaging_dir $root/packaging" \
  packaging/imedge-node-rust.spec
