#!/usr/bin/env bash
#
# Self-test of packaging/release.sh, the release archives of the edge node and of the hub
# (OPS-node-and-hub-released-apart). It runs a copy of the script in a tree of the files it reads,
# with --binaries and stand-ins for the programs, so that nothing is built: the archives a tag
# makes, their names and content, their checksums, the tag held to the crate's version, and the
# arguments refused. That the release binaries build and are static, scripts/check-build.sh
# decides; that install.sh installs from an archive's directory bin, scripts/test-check-install.sh.
#
# Verifies: OPS-node-and-hub-released-apart
# Inputs: packaging/ rust-toolchain.toml Cargo.toml Cargo.lock crates/imedge-node/Cargo.toml crates/imedge-hub/Cargo.toml crates/imedge-link/src/lib.rs LICENSE THIRD-PARTY-NOTICES.md
#
# Usage:
#     scripts/test-release.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"

# The cases decide the base of the roles extension themselves: one the environment sets, as the
# build job of release.yml does, must not reach them.
unset IMEDGE_ROLES_OID_BASE

# The tree the copy of the script reads, with the versions 1.2.3 of the node and 4.5.6 of the hub.
tree="$work/tree"
mkdir -p "$tree/crates/imedge-node" "$tree/crates/imedge-hub" "$tree/crates/imedge-link/src"
cp -R "$ROOT/packaging" "$tree/"
cp "$ROOT/LICENSE" "$ROOT/THIRD-PARTY-NOTICES.md" "$tree/"
cp "$ROOT/crates/imedge-link/src/lib.rs" "$tree/crates/imedge-link/src/"
sed 's/^version = ".*"$/version = "1.2.3"/' "$ROOT/crates/imedge-node/Cargo.toml" \
  > "$tree/crates/imedge-node/Cargo.toml"
sed 's/^version = ".*"$/version = "4.5.6"/' "$ROOT/crates/imedge-hub/Cargo.toml" \
  > "$tree/crates/imedge-hub/Cargo.toml"

# A stand-in of packaging/notices.py, which names its arguments, so that the cases see which
# crates each archive's notices cover; the real one runs against this repository below. It refuses
# to run anywhere but in the tree, whose workspace cargo would read.
printf '%s\n' 'import os, sys' \
  "if not os.path.samefile(os.getcwd(), '$tree'): sys.exit('notices.py ran in ' + os.getcwd())" \
  'print("notices of " + " ".join(sys.argv[1:]))' > "$tree/packaging/notices.py"

# The stand-ins of the programs, each a line that names it; the hub with the feature mysql in
# mysql/.
bins="$work/bins"
mkdir -p "$bins/mysql"
for program in imedge imedge-shadow-compare imedge-hub; do echo "$program" > "$bins/$program"; done
echo "imedge-hub mysql" > "$bins/mysql/imedge-hub"

# release <out> <args>... — the copy of the script with the stand-ins, run outside the tree; its
# output in <out>.log.
# shellcheck disable=SC2317,SC2329 # run by the cases
release() {
  local out="$1"; shift
  (cd "$work" && bash "$tree/packaging/release.sh" --binaries "$bins" "$@") > "$out.log" 2>&1
}

# shellcheck disable=SC2317,SC2329 # run by check
node_archive() {
  local out="$work/node" list
  release "$out" node-v1.2.3 x86_64-unknown-linux-musl "$out" || { cat "$out.log" >&2; return 1; }
  [[ "$(cd "$out" && ls)" == "imedge-node-1.2.3-x86_64.tar.gz"$'\n'"imedge-node-1.2.3-x86_64.tar.gz.sha256" ]] \
    || { ls "$out" >&2; return 1; }
  list="$(tar -tzvf "$out/imedge-node-1.2.3-x86_64.tar.gz")"
  local entry
  for entry in 'rwxr-xr-x .* imedge-node-1.2.3-x86_64/bin/imedge$' \
    'rwxr-xr-x .* imedge-node-1.2.3-x86_64/bin/imedge-shadow-compare$' \
    'rwxr-xr-x .* imedge-node-1.2.3-x86_64/packaging/install.sh$' \
    'rw-r--r-- .* imedge-node-1.2.3-x86_64/packaging/imedge.service$' \
    'rw-r--r-- .* imedge-node-1.2.3-x86_64/LICENSE$' \
    'rw-r--r-- .* imedge-node-1.2.3-x86_64/THIRD-PARTY-NOTICES.md$' \
    'rw-r--r-- .* imedge-node-1.2.3-x86_64/VERSION$' \
    'rw-r--r-- .* imedge-node-1.2.3-x86_64/licenses/THIRD-PARTY-LICENSES.md$' \
    'rw-r--r-- .* imedge-node-1.2.3-x86_64/licenses/rust-library-COPYRIGHT.html$' \
    'rw-r--r-- .* imedge-node-1.2.3-x86_64/licenses/musl-COPYRIGHT$' \
    'rw-r--r-- .* imedge-node-1.2.3-x86_64/licenses/libunwind-LICENSE.TXT$' ' 0/0 '; do
    grep -Eq -- "$entry" <<< "$list" || { echo "no entry $entry in:" >&2; echo "$list" >&2; return 1; }
  done
  # The licences of musl and libunwind are the texts of packaging/licenses/, byte for byte.
  local name
  for name in musl-COPYRIGHT libunwind-LICENSE.TXT; do
    tar -xzOf "$out/imedge-node-1.2.3-x86_64.tar.gz" "imedge-node-1.2.3-x86_64/licenses/$name" \
      | cmp -s - "$ROOT/packaging/licenses/$name" || { echo "licenses/$name differs" >&2; return 1; }
  done
  if grep -Eq 'release\.sh|notices\.py|bin/imedge-hub' <<< "$list"; then
    echo "the node's archive holds release.sh, notices.py, or the hub:" >&2; echo "$list" >&2
    return 1
  fi
}

# shellcheck disable=SC2317,SC2329 # run by check
checksum_verifies() {
  (cd "$work/node" && sha256sum --quiet -c imedge-node-1.2.3-x86_64.tar.gz.sha256)
}

# shellcheck disable=SC2317,SC2329 # run by check
version_file() {
  local got
  got="$(tar -xzOf "$work/node/imedge-node-1.2.3-x86_64.tar.gz" imedge-node-1.2.3-x86_64/VERSION)"
  local line
  for line in 'product imedge-node 1.2.3' 'target x86_64-unknown-linux-musl' 'hub-link 1' 'commit .+'; do
    grep -Eqx -- "$line" <<< "$got" || { echo "no line $line in:" >&2; echo "$got" >&2; return 1; }
  done
}

# shellcheck disable=SC2317,SC2329 # run by check
test_base_warned() {
  local got
  got="$(tar -xzOf "$work/node/imedge-node-1.2.3-x86_64.tar.gz" imedge-node-1.2.3-x86_64/VERSION)"
  grep -q 'IMEDGE_ROLES_OID_BASE is not set' "$work/node.log" \
    && grep -qx 'roles-oid-base 1.3.6.1.4.1.32473 (the test base of RFC 5612: not for production use)' <<< "$got"
}

# shellcheck disable=SC2317,SC2329 # run by check
own_base_recorded() {
  local out="$work/oid"
  IMEDGE_ROLES_OID_BASE=1.3.6.1.4.1.99999 release "$out" node-v1.2.3 aarch64-unknown-linux-musl "$out" \
    || { cat "$out.log" >&2; return 1; }
  local got
  got="$(tar -xzOf "$out/imedge-node-1.2.3-aarch64.tar.gz" imedge-node-1.2.3-aarch64/VERSION)"
  ! grep -q 'not set' "$out.log" && grep -qx 'roles-oid-base 1.3.6.1.4.1.99999' <<< "$got"
}

# shellcheck disable=SC2317,SC2329 # run by check
hub_archives() {
  local out="$work/hub" plain mysql list got
  release "$out" hub-v4.5.6 aarch64-unknown-linux-musl "$out" || { cat "$out.log" >&2; return 1; }
  [[ -f "$out/imedge-hub-4.5.6-aarch64.tar.gz.sha256" && -f "$out/imedge-hub-mysql-4.5.6-aarch64.tar.gz.sha256" ]] \
    || { ls "$out" >&2; return 1; }
  plain="$(tar -xzOf "$out/imedge-hub-4.5.6-aarch64.tar.gz" imedge-hub-4.5.6-aarch64/bin/imedge-hub)"
  mysql="$(tar -xzOf "$out/imedge-hub-mysql-4.5.6-aarch64.tar.gz" imedge-hub-mysql-4.5.6-aarch64/bin/imedge-hub)"
  [[ "$plain" == imedge-hub && "$mysql" == "imedge-hub mysql" ]] \
    || { echo "the hub archives hold '$plain' and '$mysql'" >&2; return 1; }
  list="$(tar -tzf "$out/imedge-hub-4.5.6-aarch64.tar.gz")"
  got="$(tar -xzOf "$out/imedge-hub-mysql-4.5.6-aarch64.tar.gz" imedge-hub-mysql-4.5.6-aarch64/VERSION)"
  ! grep -q 'bin/imedge$' <<< "$list" && grep -qx 'product imedge-hub-mysql 4.5.6' <<< "$got"
}

# notices_of <archive> <directory> <line> — the archive's THIRD-PARTY-LICENSES.md is the line.
# shellcheck disable=SC2317,SC2329 # run by check
notices_of() {
  local got
  got="$(tar -xzOf "$1" "$2/licenses/THIRD-PARTY-LICENSES.md")"
  [[ "$got" == "$3" ]] || { echo "$2: '$got'" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
notices_per_archive() {
  notices_of "$work/node/imedge-node-1.2.3-x86_64.tar.gz" imedge-node-1.2.3-x86_64 \
    "notices of x86_64-unknown-linux-musl imedge-node imedge-adapter-php-hub" \
    && notices_of "$work/hub/imedge-hub-4.5.6-aarch64.tar.gz" imedge-hub-4.5.6-aarch64 \
      "notices of aarch64-unknown-linux-musl imedge-hub" \
    && notices_of "$work/hub/imedge-hub-mysql-4.5.6-aarch64.tar.gz" \
      imedge-hub-mysql-4.5.6-aarch64 "notices of aarch64-unknown-linux-musl imedge-hub+mysql"
}

# The version of musl whose COPYRIGHT packaging/licenses/musl-COPYRIGHT is. A toolchain that links
# another version fails the case below, until that file is taken from the new version's tag and this
# line names it.
musl_copyright_version=1.2.5

# shellcheck disable=SC2317,SC2329 # run by check
musl_of_the_toolchain() {
  local sysroot target got
  sysroot="$(rustc --print sysroot)" || return 1
  for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
    got="$(ar p "$sysroot/lib/rustlib/$target/lib/self-contained/libc.a" version.lo \
      | strings | grep -xE '[0-9]+\.[0-9]+\.[0-9]+')" || { echo "no musl version in $target" >&2; return 1; }
    [[ "$got" == "$musl_copyright_version" ]] \
      || { echo "$target links musl $got, musl-COPYRIGHT is of $musl_copyright_version" >&2; return 1; }
  done
}

# The real packaging/notices.py on this repository: the crates of the edge's programs, each with
# its licence text, and none of the workspace.
# shellcheck disable=SC2317,SC2329 # run by check
real_notices() {
  local got crate
  got="$(cd "$ROOT" && python3 -I packaging/notices.py x86_64-unknown-linux-musl imedge-node \
    imedge-adapter-php-hub)" || return 1
  for crate in 'subtle .*BSD-3-Clause.*LICENSE' 'ring .*LICENSE-BoringSSL' \
    'async-snmp .*LICENSE-MIT' 'redb .*LICENSE'; do
    grep -Eq -- "^- $crate" <<< "$got" || { echo "no notice of $crate" >&2; return 1; }
  done
  if grep -Eq '^- imedge-' <<< "$got"; then
    echo "a crate of the workspace is listed" >&2; return 1
  fi
  grep -q 'Redistribution and use in source and binary forms' <<< "$got" || return 1
  # A crate whose licences lie in a directory LICENSES/, as crc-catalog of the hub's SQLite.
  got="$(cd "$ROOT" && python3 -I packaging/notices.py x86_64-unknown-linux-musl imedge-hub)" \
    || return 1
  grep -Eq '^- crc-catalog .*LICENSES/MIT.txt' <<< "$got" \
    || { echo "no notice of crc-catalog from LICENSES/" >&2; return 1; }
}

# A workspace whose one program links a crate without a licence file: refused, naming it.
# shellcheck disable=SC2317,SC2329 # run by check
no_licence_refused() {
  local ws="$work/ws" got
  mkdir -p "$ws/crates/app/src" "$ws/vendor/bare/src"
  printf '%s\n' '[workspace]' 'members = ["crates/app"]' 'resolver = "2"' > "$ws/Cargo.toml"
  printf '%s\n' '[package]' 'name = "app"' 'version = "0.1.0"' 'edition = "2021"' \
    '[dependencies]' 'bare = { path = "../../vendor/bare" }' > "$ws/crates/app/Cargo.toml"
  printf '%s\n' '[package]' 'name = "bare"' 'version = "0.2.0"' 'edition = "2021"' \
    'license = "MIT"' > "$ws/vendor/bare/Cargo.toml"
  echo 'fn main() {}' > "$ws/crates/app/src/main.rs"
  : > "$ws/vendor/bare/src/lib.rs"
  (cd "$ws" && cargo generate-lockfile -q --offline) || return 1
  if got="$(cd "$ws" && python3 -I "$ROOT/packaging/notices.py" x86_64-unknown-linux-musl app 2>&1)"; then
    echo "taken: $got" >&2; return 1
  fi
  grep -q 'the crate bare 0.2.0 (MIT) has no licence file' <<< "$got" \
    || { echo "$got" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
same_bytes_twice() {
  local out="$work/again" times
  release "$out" hub-v4.5.6 aarch64-unknown-linux-musl "$out" || { cat "$out.log" >&2; return 1; }
  cmp -s "$out/imedge-hub-4.5.6-aarch64.tar.gz" "$work/hub/imedge-hub-4.5.6-aarch64.tar.gz" \
    || return 1
  # Every entry carries the time of SOURCE_DATE_EPOCH, never the time of the run.
  out="$work/epoch"
  SOURCE_DATE_EPOCH=1000000000 release "$out" node-v1.2.3 x86_64-unknown-linux-musl "$out" \
    || { cat "$out.log" >&2; return 1; }
  times="$(TZ=UTC tar --full-time -tvzf "$out/imedge-node-1.2.3-x86_64.tar.gz" | awk '{print $4, $5}' | sort -u)"
  [[ "$times" == "2001-09-09 01:46:40" ]] || { echo "entry times: $times" >&2; return 1; }
}

# refused <code> <needle> <args>... — the script exits with the code, names the needle, and
# writes no archive.
# shellcheck disable=SC2317,SC2329 # run by check
refused() {
  local code="$1" needle="$2" out="$work/refused" got; shift 2
  rm -rf "$out"
  release "$out" "$@"
  got=$?
  if ((got != code)) || ! grep -qF -- "$needle" "$out.log" || compgen -G "$out/*.tar.gz" > /dev/null; then
    echo "exit $got:" >&2; cat "$out.log" >&2; return 1
  fi
}

check "a node tag: one archive of the edge's programs, packaging, licences, and VERSION" node_archive
check "the checksum beside the archive verifies it" checksum_verifies
check "VERSION names the product, the version, the target, the commit, and the hub link" version_file
check "without IMEDGE_ROLES_OID_BASE: a warning, and VERSION names the test base" test_base_warned
check "with IMEDGE_ROLES_OID_BASE: VERSION names that base, no warning" own_base_recorded
check "a hub tag: the hub without and with the feature mysql, apart, and no edge program" hub_archives
check "each archive's notices cover the crates of its programs, the hub's with mysql apart" \
  notices_per_archive
check "the real notices name each linked crate with its licence text, a LICENSES/ directory too" \
  real_notices
check "a linked crate without a licence file is refused, by name" no_licence_refused
check "the musl the toolchain links is the version of packaging/licenses/musl-COPYRIGHT" \
  musl_of_the_toolchain
check "the same commit packs the same bytes twice, each entry at SOURCE_DATE_EPOCH" same_bytes_twice
check "a tag whose version differs from the crate's is refused" \
  refused 1 "imedge-node has the version '1.2.3'" node-v1.2.4 x86_64-unknown-linux-musl "$work/refused"
check "a tag of neither program is refused" \
  refused 2 "neither node-v<version> nor hub-v<version>" v1.2.3 x86_64-unknown-linux-musl "$work/refused"
check "a version that is no <major>.<minor>.<patch> is refused" \
  refused 2 "neither node-v" node-v1.2 x86_64-unknown-linux-musl "$work/refused"
check "a target that is not a release target is refused" \
  refused 2 "not one of the release targets" hub-v4.5.6 x86_64-unknown-linux-gnu "$work/refused"
rm "$bins/imedge-shadow-compare"
check "a program the build did not make is refused" \
  refused 1 "no program $bins/imedge-shadow-compare" node-v1.2.3 x86_64-unknown-linux-musl "$work/refused"
summary "Release self-test"
