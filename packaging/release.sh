#!/usr/bin/env bash
#
# Builds the release archives of one tag (OPS-node-and-hub-released-apart). The edge node and the
# hub are released apart, each with a version of its own:
#
#   node-v<version>  the version of crates/imedge-node/Cargo.toml; one archive,
#                    imedge-node-<version>-<arch>.tar.gz, with bin/imedge and
#                    bin/imedge-shadow-compare
#   hub-v<version>   the version of crates/imedge-hub/Cargo.toml; two archives, each with
#                    bin/imedge-hub: imedge-hub-<version>-<arch>.tar.gz, built without the Cargo
#                    feature mysql (SQLite mode alone), and
#                    imedge-hub-mysql-<version>-<arch>.tar.gz, built with it (SQLite mode and
#                    MySQL mode)
#
# A version is <major>.<minor>.<patch>, with an optional pre-release suffix '-<id>'. The tag's
# version must be the version of the crate it names; the script refuses a tag that differs, so that
# 'imedge --version' and 'imedge-hub --version' print the version of the archive.
#
# Each archive holds one directory, named as the archive without .tar.gz, with:
#   bin/                    the program or programs above, mode 0755
#   packaging/              every file of packaging/ but this script and notices.py, the
#                           scripts mode 0755, the rest 0644; 'packaging/install.sh --release bin'
#                           installs from the archive, with --hub for a hub archive
#   LICENSE, THIRD-PARTY-NOTICES.md
#   licenses/               THIRD-PARTY-LICENSES.md, the licence texts of every crate the programs
#                           link, from packaging/notices.py, which is no part of an archive;
#                           rust-library-COPYRIGHT.html, the notices of the Rust standard library,
#                           which the toolchain ships; and musl-COPYRIGHT and libunwind-LICENSE.TXT
#                           of packaging/licenses/, the licences of the C library and the unwinder
#                           that the musl targets link statically
#   VERSION                 the product and its version, the target, the commit, the major versions
#                           of the hub link the build speaks (VERSIONS of crates/imedge-link), and
#                           the base of the roles extension it was built with
# Beside each archive, <archive>.sha256 holds its SHA-256 in the format of sha256sum.
#
# The build is 'cargo build --release --locked --target <target>' as the README's Build, Test &
# Run says, the hub with its feature mysql in a target directory of its own, as
# scripts/check-build.sh builds it; that script, which CI runs on every commit, checks that the
# binaries are static. IMEDGE_ROLES_OID_BASE, where set and not empty, is the base of the roles
# extension; unset or empty, the build takes the test base 1.3.6.1.4.1.32473, and VERSION says so.
# With --binaries the script builds nothing and packs the programs of that directory instead, the
# hub with the feature mysql from its subdirectory mysql/; scripts/test-release.sh runs it so.
#
# Usage:
#     packaging/release.sh [--binaries <dir>] <tag> <target> <out-dir>
#
#   <target>  x86_64-unknown-linux-musl or aarch64-unknown-linux-musl
#   <out-dir> where the archives and their checksums go; made where it does not exist
#
# Exit code 0 once every archive is written, 1 when the build or a check fails, 2 on a wrong
# argument.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/.." && pwd)"
usage="packaging/release.sh [--binaries <dir>] <tag> <target> <out-dir>"
bad() { echo "release.sh: $1 — usage: $usage" >&2; exit 2; }
fail() { echo "release.sh: $1" >&2; exit 1; }

binaries=""
if [[ "${1:-}" == --binaries ]]; then
  (($# >= 2)) || bad "'--binaries' needs a directory"
  binaries="$(cd "$2" && pwd)" || bad "no directory $2"
  shift 2
fi
(($# == 3)) || bad "three arguments needed"
tag="$1" target="$2" out="$3"

semver='[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?'
if [[ "$tag" =~ ^node-v($semver)$ ]]; then
  product=node crate=imedge-node
elif [[ "$tag" =~ ^hub-v($semver)$ ]]; then
  product=hub crate=imedge-hub
else
  bad "the tag $tag is neither node-v<version> nor hub-v<version>"
fi
version="${BASH_REMATCH[1]}"
case "$target" in
  x86_64-unknown-linux-musl | aarch64-unknown-linux-musl) arch="${target%%-*}" ;;
  *) bad "the target $target is not one of the release targets" ;;
esac

# The crate's own version, the first 'version = "…"' of its manifest.
manifest="$root/crates/$crate/Cargo.toml"
crate_version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$manifest" | head -n 1)"
[[ "$crate_version" == "$version" ]] \
  || fail "the tag $tag names the version $version, but $crate has the version '${crate_version:-none}' in crates/$crate/Cargo.toml"

oid_base="${IMEDGE_ROLES_OID_BASE:-}"
if [[ -z "$oid_base" ]]; then
  unset IMEDGE_ROLES_OID_BASE
  oid_line="1.3.6.1.4.1.32473 (the test base of RFC 5612: not for production use)"
  echo "release.sh: warning: IMEDGE_ROLES_OID_BASE is not set; the build takes the test base 1.3.6.1.4.1.32473" >&2
else
  export IMEDGE_ROLES_OID_BASE="$oid_base"
  oid_line="$oid_base"
fi

# build <target-dir> <cargo arguments>... — one release build for the target.
build() {
  local dir="$1"; shift
  cargo build --release --locked --target "$target" --target-dir "$dir" "$@"
}

target_dir="${CARGO_TARGET_DIR:-$root/target}"
if [[ -z "$binaries" ]]; then
  # As scripts/check-build.sh: no build calls protoc (OPS-hub-link-crates-chosen §2), and clang
  # cross-compiles the C code for aarch64 against the headers of musl-dev:arm64
  # (OPS-devcontainer-carries-arm64-musl-headers §8).
  export PROTOC=/nonexistent/protoc-is-not-used
  export CC_aarch64_unknown_linux_musl="${CC_aarch64_unknown_linux_musl:-clang}"
  if [[ "$target" == aarch64-* ]]; then
    command -v clang > /dev/null || fail "no clang, which builds the C code for aarch64"
  fi
  clang_include="$(clang -print-resource-dir 2> /dev/null || true)/include"
  export CFLAGS_aarch64_unknown_linux_musl="${CFLAGS_aarch64_unknown_linux_musl:-"-nostdinc -isystem $clang_include -isystem ${AARCH64_MUSL_INCLUDE:-/usr/include/aarch64-linux-musl}"}"
  if [[ "$product" == node ]]; then
    build "$target_dir" -p imedge-node --bin imedge
    build "$target_dir" -p imedge-adapter-php-hub --bin imedge-shadow-compare
  else
    build "$target_dir" -p imedge-hub --bin imedge-hub
    build "$target_dir/mysql" -p imedge-hub --bin imedge-hub --features mysql
  fi
  binaries="$target_dir/$target/release"
  mysql_binaries="$target_dir/mysql/$target/release"
else
  mysql_binaries="$binaries/mysql"
fi

commit="$(git -C "$root" rev-parse HEAD 2> /dev/null || echo unknown)"
# The time of every file in the archives: SOURCE_DATE_EPOCH, else the commit's, so that one commit
# packs the same bytes twice.
epoch="${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct 2> /dev/null || echo 0)}"
link_versions="$(sed -n 's/^pub const VERSIONS: &\[u32\] = &\[\(.*\)\];$/\1/p' "$root/crates/imedge-link/src/lib.rs")"
[[ -n "$link_versions" ]] || fail "found no VERSIONS of the hub link in crates/imedge-link/src/lib.rs"
# The notices of the Rust standard library: the file the toolchain ships for that purpose. It holds
# no licence of musl or libunwind, which packaging/licenses/ keeps.
library_copyright="$(rustc --print sysroot 2> /dev/null)/share/doc/rust/COPYRIGHT-library.html" \
  || fail "no rustc, whose toolchain holds the notices of the Rust library"
[[ -f "$library_copyright" ]] || fail "the toolchain holds no $library_copyright"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

# pack <name> <crates> <program>... — one archive <name>-<version>-<arch>.tar.gz of the programs,
# each given as <source path>; <crates> names the packages that build them, separated by blanks,
# each as packaging/notices.py takes it, for the licences of what they link.
pack() {
  local name="$1" crates="$2"; shift 2
  local base="$name-$version-$arch" program file
  local dir="$stage/$base"
  install -d -m 0755 "$dir" "$dir/bin" "$dir/packaging"
  for program in "$@"; do
    [[ -f "$program" ]] || fail "no program $program; the build made none"
    install -m 0755 "$program" "$dir/bin/$(basename "$program")"
  done
  for file in "$here"/*; do
    [[ -f "$file" && "$(basename "$file")" != release.sh && "$(basename "$file")" != notices.py ]] \
      || continue
    if [[ "$file" == *.sh ]]; then
      install -m 0755 "$file" "$dir/packaging/"
    else
      install -m 0644 "$file" "$dir/packaging/"
    fi
  done
  install -m 0644 "$root/LICENSE" "$root/THIRD-PARTY-NOTICES.md" "$dir/"
  install -d -m 0755 "$dir/licenses"
  # shellcheck disable=SC2086 # the crates, one argument each
  (cd "$root" && python3 -I "$here/notices.py" "$target" $crates) \
    > "$dir/licenses/THIRD-PARTY-LICENSES.md" || fail "packaging/notices.py found no licences of $crates"
  install -m 0644 "$library_copyright" "$dir/licenses/rust-library-COPYRIGHT.html"
  install -m 0644 "$here/licenses/musl-COPYRIGHT" "$here/licenses/libunwind-LICENSE.TXT" \
    "$dir/licenses/"
  chmod 0644 "$dir/licenses/THIRD-PARTY-LICENSES.md"
  printf '%s\n' "product $name $version" "target $target" "commit $commit" \
    "hub-link $link_versions" "roles-oid-base $oid_line" > "$dir/VERSION"
  chmod 0644 "$dir/VERSION"
  tar -C "$stage" --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$epoch" -czf "$out/$base.tar.gz" "$base"
  (cd "$out" && sha256sum "$base.tar.gz" > "$base.tar.gz.sha256")
  echo "release.sh: $out/$base.tar.gz"
}

if [[ "$product" == node ]]; then
  pack imedge-node "imedge-node imedge-adapter-php-hub" "$binaries/imedge" \
    "$binaries/imedge-shadow-compare"
else
  pack imedge-hub imedge-hub "$binaries/imedge-hub"
  pack imedge-hub-mysql imedge-hub+mysql "$mysql_binaries/imedge-hub"
fi
