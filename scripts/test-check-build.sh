#!/usr/bin/env bash
#
# Self-test of scripts/check-build.sh.
#
# Each case copies the repository's workspace into a throwaway directory, adds one crate to the
# domain crate on purpose, and runs the build script against the copy. A crate named openssl-sys,
# as the crate that links the system OpenSSL is named, fails at cargo deny; a crate that depends
# on cc, the crate that compiles C code, fails at the gate that only ring and libsqlite3-sys
# compile C. The added crates are local path crates, so the cases run without the network and
# stop before anything compiles; only cargo deny reads its advisory database over the network. A
# libsqlite3-sys on cc passes that gate, and a crate of that name fails the next one when it
# lacks its feature bundled, as a crate named sqlx-sqlite does with its feature load-extension,
# and any build does with LIBSQLITE3_SYS_USE_PKG_CONFIG in the environment or in
# .cargo/config.toml. A directory without the C headers of musl for aarch64 fails the first step,
# before cargo runs. Four cases put a cargo of their own first on the PATH: its cargo tree writes
# a notice on stderr, which is no crate, and fails when asked to, at the gate of cc or past it
# at the gate of SQLite, which fails that gate; its clippy stops a case that a gate let through.
# Two cases make one composition crate depend on the other role's, or on an adapter only the other
# role wires, which fails the gate that keeps them apart. One makes the hub depend on the MySQL
# adapter outside its feature mysql, which fails the gate that keeps the MySQL client out of the
# default hub. One makes the feature mysql of the hub bring the feature testing of the SQLite
# adapter, and one makes the TCP adapter depend on the protocol crate proto-tcp with its feature
# testing, which each fail the gate that keeps the hooks for tests out of the release builds. A
# third cargo passes every step up to the static release and builds the comparison of the shadow
# operation as a dynamically linked program, which fails that step. The same cargo, on a copy that
# is a git repository, holds that a run without --static-release builds the release binaries only
# after a change to a file they depend on, or to a line of the copy's build script that the step
# runs, and names the step it skipped. With it and a docker of the self-test that starts no
# container, --install installs in each distribution, tries the images after one that failed, and
# then fails. The workspace as it stands passes in the run of check-build.sh itself.
#
# The cases of scripts/fixtures/check-build.txt hold the lint on queues and reads without a bound,
# and on writes of async-snmp to a device: a crate crates/bounds joins one copy of the workspace,
# and each case writes its files anew, so clippy checks again only that crate. These cases compile,
# into a target directory of this run alone inside the one CARGO_TARGET_DIR names, else inside this
# repository's, removed at the end. Cargo names the units of a path crate by its path below the
# workspace root, so a copy that shared a target directory with another copy, or with the
# repository itself, would share their units: a crate another copy checked after this copy last
# wrote it counts as fresh, and cargo replays that copy's diagnostics instead of linting this one.
# Their cargo stops the build that follows the lints. Two cases hold the line each step prints when
# it ends, with the whole seconds it ran.
#
# The cases of scripts/fixtures/check-build-roles.txt hold which tests the step Tests of each role
# runs: a test whose code names a feature runs in the build that turns it on or off, unless that
# build leaves its file empty, a test without a gate runs in no such build, and the edge and the
# hub alone build every test. Their cargo compiles nothing, but for one case: the stale test of
# ticket 14 of the hub, put back, fails the step in the edge's build without its feature php-hub.
# Their cargo also logs each command of one run, which holds that each cargo test of the hub alone
# follows a build of the edge's program with its default features, the program the hub's tests run.
#
# The cases of scripts/fixtures/check-build-log.txt hold that a failing step keeps its whole output
# in a log under .scratch/ that the last line names, that a run that passes leaves none, and that
# the step Tests names every failing test: their cargo compiles and runs the tests of one crate of
# the copy alone, in place of the workspace's. They hold too that a test that checks nothing fails
# the step where every tool its notice names is installed, and is reported otherwise (decision 10
# of 2026-12-11): a test of that crate prints a notice and passes, or, for the step Tests of each
# role, their cargo prints the output libtest prints for such a test.
#
# Verifies: SEC-no-system-libraries, OPS-cargo-tests-name-all-failures, Q-2
# Verifies: SEC-collectors-only-read
# Verifies: ARC-roles-and-protocol-crates, DAT-central-store-own-schema
# Verifies: OPS-devcontainer-carries-arm64-musl-headers, DAT-mysql-mode-ends-with-rest
# Inputs: scripts/check-build.sh scripts/check-install.sh .cargo/ scripts/fixtures/check-build.txt scripts/fixtures/check-build-roles.txt scripts/fixtures/check-build-log.txt clippy.toml deny.toml Cargo.toml Cargo.lock rust-toolchain.toml crates/ scenarios/ profiles/ vendor/
#
# Usage:
#     scripts/test-check-build.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-build.sh"
# CI sets it for the run of the build script itself; each case here says what it turns on.
unset CHECK_BUILD_CI

# The target directory of this run alone; see the header.
target_base="${CARGO_TARGET_DIR:-$ROOT/target}"
mkdir -p "$target_base"
own_target="$(mktemp -d "$target_base/self-test-check-build.XXXXXX")"
trap 'rm -rf "$work" "$own_target"' EXIT
export CARGO_TARGET_DIR="$own_target"

# workspace <name> — a copy of the files of the workspace that git tracks or would track, printed
# as its path; scenarios/ and profiles/ too, which the build script of the domain crate embeds,
# and vendor/, which [patch.crates-io] builds (OPS-async-snmp-vendored-and-patched).
workspace() {
  local dir="$work/$1"
  mkdir -p "$dir"
  (cd "$ROOT" && git ls-files -z -co --exclude-standard -- Cargo.toml Cargo.lock \
    rust-toolchain.toml deny.toml clippy.toml .cargo crates scenarios profiles scripts vendor) \
    | (cd "$ROOT" && xargs -0 tar -cf -) | tar -xf - -C "$dir"
  echo "$dir"
}

# fake_crate <dir> <name> [manifest lines...] — a local crate of that name under fixture/.
fake_crate() {
  local dir="$1/fixture/$2" name="$2"
  shift 2
  mkdir -p "$dir/src"
  {
    printf '[package]\nname = "%s"\nversion = "1.0.0"\nedition = "2024"\n' "$name"
    printf 'license = "MIT"\npublish = false\n'
    printf '%s\n' "$@"
  } > "$dir/Cargo.toml"
  echo "//! A crate of the self-test." > "$dir/src/lib.rs"
}

# depend <dir> <name> [features] — the domain crate depends on the fixture crate, with the
# features, a TOML list, where given, and the lock file follows. The crates of the lock file are
# fetched first, a no-op once they are in the cache of cargo, so the update needs no network.
depend() {
  (cd "$1" && cargo fetch --locked --quiet)
  local manifest="$1/crates/imedge-domain/Cargo.toml" features=""
  [[ -z "${3:-}" ]] || features=", features = $3"
  sed "s|^\[dependencies\]|[dependencies]\n$2 = { path = \"../../fixture/$2\"$features }|" \
    "$manifest" > "$manifest.tmp" && cat "$manifest.tmp" > "$manifest" && rm "$manifest.tmp"
  (cd "$1" && cargo update --workspace --offline --quiet)
}

# expect <name> <dir> <needle...> — the build script fails on the copy, and its output holds each
# needle.
expect() {
  local name="$1" dir="$2" out rc needle
  shift 2
  out="$(bash "$CHECK" --root "${dir:?}" 2>&1)"; rc=$?
  if ((rc == 1)); then
    for needle in "$@"; do
      grep -qF -- "$needle" <<< "$out" || { rc="no '$needle'"; break; }
    done
  fi
  if [[ "$rc" == 1 ]]; then
    passed=$((passed + 1))
    return
  fi
  failed=$((failed + 1))
  echo "FAIL: $name (expected exit 1 and each of: $*; got $rc)" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$out" >&2
}

dir="$(workspace openssl)"
fake_crate "$dir" openssl-sys
depend "$dir" openssl-sys
expect "a crate that links OpenSSL fails at cargo deny" "$dir" "openssl-sys" "banned" \
  "Dependency gates (cargo deny) failed"

dir="$(workspace cc)"
fake_crate "$dir" cc
fake_crate "$dir" sneaky "[build-dependencies]" "cc = { path = \"../cc\" }"
depend "$dir" sneaky
expect "a crate other than ring and libsqlite3-sys that compiles C fails" "$dir" "sneaky" \
  "Only ring and libsqlite3-sys compile C code failed"

# SQLite only from the bundled source, and without the loading of extensions
# (SEC-no-system-libraries §3, DAT-central-store-own-schema §14, §15). The libsqlite3-sys of the
# workspace compiles C and passes that gate; one of the fixture without a feature bundled fails the
# next one. The fixture lies inside the copy, so it is a member of the workspace whose features the
# gate turns on, and it offers no feature bundled to turn on.
dir="$(workspace unbundled)"
fake_crate "$dir" libsqlite3-sys
depend "$dir" libsqlite3-sys
expect "a libsqlite3-sys without its bundled source fails" "$dir" \
  "only ring and libsqlite3-sys compile C code" "[build/sqlite:unbundled]" \
  "SQLite bundled, without extensions failed"

dir="$(workspace extensions)"
fake_crate "$dir" sqlx-sqlite "[features]" "load-extension = []"
depend "$dir" sqlx-sqlite '["load-extension"]'
expect "a feature that loads SQLite extensions fails" "$dir" \
  "sqlx-sqlite has the feature load-extension" "[build/sqlite:extensions]" \
  "SQLite bundled, without extensions failed"

dir="$(workspace pkg-config)"
LIBSQLITE3_SYS_USE_PKG_CONFIG=1 expect "a system SQLite through pkg-config fails" "$dir" \
  "[build/sqlite:system]" "SQLite bundled, without extensions failed"

# The C headers of musl for aarch64 (OPS-devcontainer-carries-arm64-musl-headers §9): without
# them the build script fails first, naming the package, before cargo builds anything.
dir="$(workspace musl)"
AARCH64_MUSL_INCLUDE="$work/no-headers" expect "missing musl headers for aarch64 fail first" \
  "$dir" "musl-dev:arm64" "[build/musl:headers]" "C headers of musl for aarch64 failed"

# wire <dir> <crate> <dep> — the workspace crate <crate> depends on the workspace crate <dep>,
# and the lock file follows; no network, as in depend.
wire() {
  (cd "$1" && cargo fetch --locked --quiet)
  local manifest="$1/crates/$2/Cargo.toml"
  sed "s|^\[dependencies\]|[dependencies]\n$3 = { path = \"../$3\" }|" \
    "$manifest" > "$manifest.tmp" && cat "$manifest.tmp" > "$manifest" && rm "$manifest.tmp"
  (cd "$1" && cargo update --workspace --offline --quiet)
}

# The composition crates stand apart (ARC-roles-and-protocol-crates §10): the edge's on the hub's,
# and the hub's on an adapter only the edge wires, each fail at the gate, before anything compiles.
dir="$(workspace edge-on-hub)"
wire "$dir" imedge-node imedge-hub
expect "the edge's composition crate on the hub's fails" "$dir" \
  "imedge-node depends on imedge-hub, which belongs to the role hub alone [build/roles:apart]" \
  "Composition crates apart failed"

dir="$(workspace hub-on-snmp)"
wire "$dir" imedge-hub imedge-adapter-snmp
expect "the hub's composition crate on an adapter of the edge fails" "$dir" \
  "imedge-hub depends on imedge-adapter-snmp, which belongs to the role edge alone" \
  "Composition crates apart failed"

# The hub without its feature mysql holds no MySQL client (DAT-mysql-mode-ends-with-rest §1): a
# hub that depends on the MySQL adapter always, not under its feature, fails at the gate, before
# anything compiles.
dir="$(workspace hub-mysql-always)"
(cd "$dir" && cargo fetch --locked --quiet)
manifest="$dir/crates/imedge-hub/Cargo.toml"
always='imedge-adapter-php-mysql.workspace = true'
optional='imedge-adapter-php-mysql = { workspace = true, optional = true }'
sed -e "s|^$optional\$|$always|" \
  -e 's|^mysql = \["dep:imedge-adapter-php-mysql", |mysql = [|' \
  -e '/^  "dep:imedge-adapter-php-mysql",$/d' "$manifest" > "$manifest.tmp" \
  && cat "$manifest.tmp" > "$manifest" && rm "$manifest.tmp"
grep -qx "$always" "$manifest" \
  || { echo "self-test: no optional MySQL adapter in the hub's manifest to make always" >&2; exit 2; }
(cd "$dir" && cargo update --workspace --offline --quiet)
expect "the hub that holds the MySQL adapter without its feature fails" "$dir" \
  "imedge-hub without its feature mysql depends on imedge-adapter-php-mysql" \
  "imedge-hub without its feature mysql depends on sqlx-mysql" "[build/mysql:default]" \
  "The hub without its feature mysql holds no MySQL client failed"

# No release build turns on a feature testing, the hooks for tests: a hub whose feature mysql, which
# one release build has and the default build has not, brings the one of the SQLite adapter fails at
# the gate. The hub's dev-dependencies turn the same feature on and fail no case that passes it.
dir="$(workspace hub-mysql-testing)"
manifest="$dir/crates/imedge-hub/Cargo.toml"
sed 's|^mysql = \[|mysql = ["imedge-adapter-sqlite/testing", |' "$manifest" > "$manifest.tmp" \
  && cat "$manifest.tmp" > "$manifest" && rm "$manifest.tmp"
grep -q '^mysql = \["imedge-adapter-sqlite/testing"' "$manifest" \
  || { echo "self-test: no feature mysql in the hub's manifest to extend" >&2; exit 2; }
expect "a release build with a feature testing fails" "$dir" \
  "the release build of imedge-hub --features=mysql turns on the feature testing of imedge-adapter-sqlite" \
  "[build/testing:release]" "No release build with the hooks for tests failed"

# The gate holds every member of the workspace, not the crates named imedge-* alone: the TCP
# adapter, which the edge's release build holds, on the protocol crate proto-tcp with its feature
# testing fails it too.
dir="$(workspace proto-tcp-testing)"
manifest="$dir/crates/imedge-adapter-tcp/Cargo.toml"
sed 's|^proto-tcp.workspace = true$|proto-tcp = { workspace = true, features = ["testing"] }|' \
  "$manifest" > "$manifest.tmp" && cat "$manifest.tmp" > "$manifest" && rm "$manifest.tmp"
[[ "$(grep -c '^proto-tcp = { workspace = true, features = \["testing"\] }$' "$manifest")" == 2 ]] \
  || { echo "self-test: no proto-tcp among the TCP adapter's dependencies to extend" >&2; exit 2; }
expect "a release build with the feature testing of a protocol crate fails" "$dir" \
  "the release build of imedge-node turns on the feature testing of proto-tcp" \
  "[build/testing:release]" "No release build with the hooks for tests failed"

# A cargo that writes a notice on stderr for cargo tree, as a wait for the lock of the package
# cache does, fails cargo tree on FAKE_TREE_ERROR, past the tree of cc too with
# FAKE_TREE_ERROR_PAST_CC, and stops at clippy. Between the gate of cc and clippy, the other
# gates on the dependencies run cargo tree too, past the notice.
real_cargo="$(command -v cargo)"
mkdir -p "$work/bin"
cat > "$work/bin/cargo" << FAKE
#!/usr/bin/env bash
case "\$1" in
  tree)
    echo "    Blocking waiting for file lock on package cache" >&2
    if [[ -n "\${FAKE_TREE_ERROR:-}" \
      && ( -z "\${FAKE_TREE_ERROR_PAST_CC:-}" || " \$* " != *" -i cc "* ) ]]; then
      echo "error: \$FAKE_TREE_ERROR" >&2
      exit 101
    fi
    exec "$real_cargo" "\$@" ;;
  clippy) echo "clippy stopped by the self-test" >&2; exit 1 ;;
  *) exec "$real_cargo" "\$@" ;;
esac
FAKE
chmod +x "$work/bin/cargo"
path="$PATH"
export PATH="$work/bin:$path"

dir="$(workspace notice)"
expect "a notice of cargo tree on stderr is no crate that compiles C" "$dir" \
  "only ring and libsqlite3-sys compile C code" "Lints (clippy) failed"

export FAKE_TREE_ERROR="the self-test breaks cargo tree"
expect "a failing cargo tree fails the gate" "$dir" "the self-test breaks cargo tree" \
  "Only ring and libsqlite3-sys compile C code failed"
# The gate of SQLite reads a tree of its own, and fails where cargo fails it.
FAKE_TREE_ERROR_PAST_CC=1 expect "a failing cargo tree fails the gate of SQLite" "$dir" \
  "only ring and libsqlite3-sys compile C code" "the self-test breaks cargo tree" \
  "SQLite bundled, without extensions failed"
unset FAKE_TREE_ERROR

# LIBSQLITE3_SYS_USE_PKG_CONFIG in the [env] of .cargo/config.toml reaches every build as the
# environment does; without the gate, the case runs on to the clippy of this cargo.
dir="$(workspace pkg-config-file)"
sed 's|^\[env\]$|[env]\nLIBSQLITE3_SYS_USE_PKG_CONFIG = "1"|' "$ROOT/.cargo/config.toml" \
  > "$dir/.cargo/config.toml"
grep -q '^LIBSQLITE3_SYS_USE_PKG_CONFIG' "$dir/.cargo/config.toml" \
  || { echo "self-test: no [env] in .cargo/config.toml to add to" >&2; exit 2; }
expect "a system SQLite through .cargo/config.toml fails" "$dir" \
  "[build/sqlite:system]" "SQLite bundled, without extensions failed"
export PATH="$path"

# A cargo that passes every step but the static release, and builds each release binary as a
# file of its own, naming it: a text file, which ldd and readelf read as no dynamic executable, or,
# for the binary FAKE_DYNAMIC names, a copy of a dynamically linked program of this host.
dynamic_program="$(type -P true)"
mkdir -p "$work/static-bin"
cat > "$work/static-bin/cargo" << FAKE
#!/usr/bin/env bash
[[ "\$1" == build && " \$* " == *" --release "* ]] || exit 0
set -- "\$@" ''
while (( \$# > 1 )); do
  case "\$1" in
    --target) target="\$2" ;;
    --bin) binary="\$2" ;;
  esac
  shift
done
out="\${CARGO_TARGET_DIR:-target}/\$target/release/\$binary"
mkdir -p "\$(dirname "\$out")"
echo "the self-test's cargo builds \$binary for \$target"
if [[ "\$binary" == "\${FAKE_DYNAMIC:-}" ]]; then
  cp "$dynamic_program" "\$out"
else
  echo "a static binary of the self-test" > "\$out"
fi
FAKE
chmod +x "$work/static-bin/cargo"
dir="$(workspace static)"
FAKE_DYNAMIC=imedge-shadow-compare PATH="$work/static-bin:$path" \
  expect "a shipped binary besides the node that links a shared library fails" \
  "$dir" "ldd finds shared libraries in" "imedge-shadow-compare" "Static release binaries failed"

# The static release step runs where it decides something (revision 2026-12-07, ticket 06):
# without --static-release, only when a file the release build depends on changed since the step
# last passed in the same target directory, and a run that skips it says so; with the option, or
# as CI runs it, always. The copy is a git repository, whose files git would track; a target
# directory of its own keeps the stamp of each pass apart from the other cases.
release_key="[build/release:skipped]"
built="the self-test's cargo builds imedge-hub for aarch64-unknown-linux-musl"
dir="$(workspace release)"
git -C "$dir" init -q
fixture "$dir"

# release_case <name> <built|skipped|failed> [args...] — the build script, run on the copy with
# the self-test's cargo and the arguments, builds the release binaries and passes, skips them and
# says so, or fails at the step. It runs the copy's own build script, whose release step the
# digest reads from the script that runs.
release_case() {
  local name="$1" want="$2" out rc got
  shift 2
  out="$(PATH="$work/static-bin:$path" CARGO_TARGET_DIR="$own_target/release" \
    bash "$dir/scripts/check-build.sh" --root "$dir" "$@" 2>&1)"; rc=$?
  got="rc $rc"
  if ((rc == 0)) && [[ "$out" == *"$built"* && "$out" != *"$release_key"* ]]; then
    got=built
  elif ((rc == 0)) && [[ "$out" != *"the self-test's cargo builds"* ]] \
    && grep -q "^check-build: skipped the static release binaries .* \[build/release:skipped\]$" \
      <<< "$out"; then
    got=skipped
  elif ((rc == 1)) && [[ "$out" == *"Static release binaries failed"* ]]; then
    got=failed
  fi
  if [[ "$got" == "$want" ]]; then
    passed=$((passed + 1))
    return
  fi
  failed=$((failed + 1))
  echo "FAIL: $name (expected the release binaries $want; got $got)" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$out" >&2
}

# edit_check <sed script> — the copy's build script, edited by the script; the self-test stops
# where the edit changes nothing, so that no case runs on a script it did not change.
edit_check() {
  local file="$dir/scripts/check-build.sh"
  sed "$1" "$file" > "$file.tmp" || exit 1
  if cmp -s "$file" "$file.tmp"; then
    echo "test-check-build: the edit '$1' changes nothing in $file" >&2
    exit 1
  fi
  cat "$file.tmp" > "$file" && rm "$file.tmp"
}

release_case "the first run builds the release binaries" built
release_case "a run with nothing changed skips them and names what it skipped" skipped
echo "// A change of the self-test, to no dependency." >> "$dir/crates/imedge-domain/src/lib.rs"
release_case "a change that touches no dependency skips them" skipped
release_case "with --static-release, a run builds them" built --static-release
echo "# A change of the self-test." >> "$dir/Cargo.lock"
release_case "a change to Cargo.lock builds them" built
release_case "the run after that pass skips them again" skipped
echo "# A change of the self-test." >> "$dir/.cargo/config.toml"
release_case "a change under .cargo/ builds them" built
echo "// A build script of the self-test." > "$dir/crates/imedge-wire/build.rs"
release_case "a new build script builds them" built
echo "# A change of the self-test." >> "$dir/rust-toolchain.toml"
release_case "a change to the toolchain builds them" built
# The digest reads the release step's functions and settings from the build script, not the
# whole file (revision 2026-12-12, ticket 02): an edit elsewhere in it keeps the stamp.
echo "# A change of the self-test." >> "$dir/scripts/check-build.sh"
release_case "a new comment in the build script skips them" skipped
edit_check 's/^echo "Build, tests, lints, and dependency gates passed\.".*/echo "Passed."/'
release_case "a changed line of the build script outside the release step skips them" skipped
edit_check 's/^RELEASE_BINARIES=(/RELEASE_BINARIES=(imedge-node:imedge-self-test /'
release_case "a change to the list of release binaries builds them" built
release_case "the run after that pass skips them again, the build script as changed" skipped
edit_check 's/cargo build --release --locked/& --quiet/'
release_case "a change to the build command of the release step builds them" built
edit_check '/^export PROTOC=/a export RUSTFLAGS="-C target-cpu=native"'
release_case "a new export in the build script builds them" built
CFLAGS_x86_64_unknown_linux_musl=-O1 \
  release_case "a variable of the build in the environment builds them" built
release_case "the run after it, without the variable, builds them again" built
TARGET_CFLAGS=-O1 release_case "a variable of cc for the target in the environment builds them" \
  built
release_case "the run after that, without the variable, builds them again" built
RUST_BACKTRACE=1 HOSTNAME=self-test \
  release_case "a variable of no build in the environment skips them" skipped
echo "# A change of the self-test." >> "$dir/crates/imedge-hub/Cargo.toml"
FAKE_DYNAMIC=imedge-hub release_case "a change to a Cargo.toml builds them, and fails" failed
release_case "the run after a failed one builds them again" built

# --install installs the release binaries in a container of each distribution, and one that fails
# fails the step after the others ran. A docker of the self-test names the image and starts none.
cat > "$work/static-bin/docker" << 'FAKE'
#!/usr/bin/env bash
echo "the self-test's docker: $*"
[[ -z "${FAKE_IMAGE_FAILS:-}" || " $* " != *" $FAKE_IMAGE_FAILS "* ]]
FAKE
chmod +x "$work/static-bin/docker"
# installed <failing image or empty> [<value of CHECK_BUILD_CI>] — the output of a run with
# --install, or without an option where the variable is given, its exit code last.
installed() {
  local args=(--static-release --install)
  [[ -z "${2:-}" ]] || args=()
  CHECK_BUILD_CI="${2:-}" FAKE_IMAGE_FAILS="$1" PATH="$work/static-bin:$path" CARGO_TARGET_DIR="$own_target/release" \
    bash "$dir/scripts/check-build.sh" --root "$dir" "${args[@]}" 2>&1
  echo "exit $?"
}
images=(debian:12 ubuntu:22.04 ubuntu:24.04 opensuse/leap:15 almalinux:8 almalinux:9)
out="$(installed "")"
check "--install passes where each container does" test "${out##*$'\n'}" = "exit 0"
for image in "${images[@]}"; do
  check "--install installs in $image" grep -qF "started in $image" \
    <<< "$(sed -n "s/^the self-test's docker: run .* -w \/src \([^ ]*\) .*/started in \1/p" <<< "$out")"
done
out="$(installed debian:12)"
check "--install fails where one container does" test "${out##*$'\n'}" = "exit 1"
check "--install tries the images after one that failed" \
  grep -qF "passed in a container of almalinux:9" <<< "$out"

out="$(installed "" 1)"
check "CHECK_BUILD_CI builds the release binaries of a run that would skip them" \
  grep -qF "$built" <<< "$out"
check "CHECK_BUILD_CI installs in each distribution" \
  test "$(grep -c "^the self-test's docker: run" <<< "$out")" -eq "${#images[@]}"

# A root that is no git repository has no list of the files the build depends on: each run
# builds the release binaries, the one after a pass too.
dir="$(workspace release-no-git)"
release_case "a root without git builds them" built
release_case "a root without git builds them again after a pass" built

# bounds_call <call> — the Rust statement of a call of the table, or exit 2 for an unknown one.
bounds_call() {
  case "$1" in
    unbounded_channel) echo 'let _ = tokio::sync::mpsc::unbounded_channel::<u8>();' ;;
    channel) echo 'let _ = std::sync::mpsc::channel::<u8>();' ;;
    read_to_end) echo 'let _ = std::io::Read::read_to_end(&mut std::io::empty(), &mut Vec::new());' ;;
    read_line) echo 'let _ = std::io::BufRead::read_line(&mut std::io::empty(), &mut String::new());' ;;
    bounded) echo 'let _ = tokio::sync::mpsc::channel::<u8>(1);' ;;
    snmp_set)
      echo 'let _ = |c: async_snmp::Client, o: async_snmp::Oid| async move {'
      echo '    c.set(&o, async_snmp::Value::Integer(1)).await'
      echo '};' ;;
    allowed)
      echo '#[allow(clippy::disallowed_methods, reason = "bounded by the self-test")]'
      echo 'let _ = tokio::sync::mpsc::unbounded_channel::<u8>();' ;;
    *) echo "fixture table: no call '$1'" >&2; exit 2 ;;
  esac
}

# bounds_tree <dir> <tree> — the files of crates/bounds in the copy <dir>, written anew from the
# steps of a case.
bounds_tree() {
  local crate="$1/crates/bounds" step file call n=0 body
  local -A files=([src/lib.rs]="" [src/tests.rs]="" [tests/queue.rs]="")
  [[ "$2" == - ]] || while IFS= read -r step; do
    file="${step%% *}" call="${step#* }" n=$((n + 1))
    [[ -v "files[$file]" ]] || { echo "fixture table: no file '$file'" >&2; exit 2; }
    body="$(bounds_call "$call")" || exit 2
    if [[ "$file" == src/lib.rs ]]; then
      files[$file]+=$'\n'"pub fn call_$n() {"
    else
      files[$file]+=$'\n#[test]\n'"fn call_$n() {"
    fi
    files[$file]+=$'\n'"    ${body//$'\n'/$'\n'    }"$'\n}\n'
  done <<< "${2//; /$'\n'}"
  rm -rf "$crate/src" "$crate/tests"
  mkdir -p "$crate/src" "$crate/tests"
  {
    echo '//! A crate of the self-test.'
    echo '#![cfg_attr(test, allow(clippy::disallowed_methods))]'
    printf '\n#[cfg(test)]\nmod tests;\n%s' "${files[src/lib.rs]}"
  } > "$crate/src/lib.rs"
  printf '%s' "${files[src/tests.rs]#$'\n'}" > "$crate/src/tests.rs"
  {
    echo '//! A test of the self-test.'
    echo '#![cfg_attr(test, allow(clippy::disallowed_methods))]'
    printf '%s' "${files[tests/queue.rs]}"
  } > "$crate/tests/queue.rs"
}

mkdir -p "$work/bounds-bin"
cat > "$work/bounds-bin/cargo" << FAKE
#!/usr/bin/env bash
if [[ "\$1" == build ]]; then echo "cargo build stopped by the self-test" >&2; exit 1; fi
exec "$real_cargo" "\$@"
FAKE
chmod +x "$work/bounds-bin/cargo"
dir="$(workspace bounds)"
(cd "$dir" && cargo fetch --locked --quiet)
mkdir -p "$dir/crates/bounds"
printf '%s\n' '[package]' 'name = "bounds"' 'version = "1.0.0"' 'edition = "2024"' \
  'license = "MIT"' 'publish = false' '' '[dependencies]' \
  'tokio = { workspace = true, features = ["sync"] }' \
  'async-snmp = { version = "0.18.1", default-features = false, features = ["crypto-rustcrypto"] }' \
  '' '[lints]' 'workspace = true' \
  > "$dir/crates/bounds/Cargo.toml"
bounds_tree "$dir" -
(cd "$dir" && cargo update --workspace --offline --quiet)

# seconds_named <output> <field> — for a field of the key build/step:seconds, whether a line that
# ends in the key holds the step's label and then the whole seconds the step ran, a whole number
# that stands as a word of its own between the label and the key; the wording around it is free.
# Any other field holds.
seconds_named() {
  local key=build/step:seconds label line rest
  [[ "$2" == "$key @ "* ]] || return 0
  label="${2#"$key @ "}"
  while IFS= read -r line; do
    [[ "$line" == *"$label"*" [$key]" ]] || continue
    rest="${line#*"$label"}" rest="${rest%" [$key]"}"
    [[ " $rest " =~ [[:space:]][0-9]+[[:space:]] ]] && return 0
  done <<< "$1"
  return 1
}

TABLE="$ROOT/scripts/fixtures/check-build.txt"
while IFS= read -r line; do
  [[ -n "$line" && "$line" != '#'* ]] || continue
  IFS=$'\x1f' read -r stop field name tree <<< "${line// | /$'\x1f'}"
  case "$stop" in
    clippy) label="Lints (clippy)" ;;
    build) label="Build" ;;
    *) echo "fixture table: '$name' stops at no step '$stop'" >&2; exit 2 ;;
  esac
  bounds_tree "$dir" "$tree"
  (cd "$dir" && cargo fmt --all)
  out="$(PATH="$work/bounds-bin:$path" bash "$CHECK" --root "$dir" 2>&1)"; rc=$?
  if ((rc == 1)) && [[ "$out" == *"check-build: $label failed"* ]] && table_holds "$out" "$field" \
    && seconds_named "$out" "$field"; then
    passed=$((passed + 1))
    continue
  fi
  failed=$((failed + 1))
  echo "FAIL: $name (expected exit 1 at '$label' with '$field'; got $rc)" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$out" >&2
done < "$TABLE"

# The cases of scripts/fixtures/check-build-roles.txt hold which tests each build of a role runs.
# Their cargo passes every step without compiling, names each cargo test of the step on the line
# check-build.sh prints for it, and stops the static release build; only for the case that puts
# the stale test of ticket 14 back does it hand the test of the edge without php-hub to cargo.
mkdir -p "$work/roles-bin"
cat > "$work/roles-bin/cargo" << FAKE
#!/usr/bin/env bash
[[ -z "\${FAKE_LOG:-}" ]] || echo "\$*" >> "\$FAKE_LOG"
case "\$1" in
  test)
    [[ -z "\${FAKE_REAL_TEST:-}" || " \$* " != *" \$FAKE_REAL_TEST "* ]] || exec "$real_cargo" "\$@"
    exit 0 ;;
  clippy | deny) exit 0 ;;
  build)
    [[ " \$* " == *" --release "* ]] || exit 0
    echo "cargo build --release stopped by the self-test" >&2
    exit 1 ;;
  *) exec "$real_cargo" "\$@" ;;
esac
FAKE
chmod +x "$work/roles-bin/cargo"
roles="$(workspace roles)"
(cd "$roles" && cargo fetch --locked --quiet)

# roles_gate <gate> — the predicate of cfg for a gate of the table.
roles_gate() {
  if [[ "$1" == not-* ]]; then echo "not(feature = \"${1#not-}\")"; else echo "feature = \"$1\""; fi
}

# roles_change <change> — applies the steps of a change to the copy, and prints each path it
# wrote or replaced, so that the next case starts from the workspace as it stands.
roles_change() {
  local step file form gate path
  [[ "$1" == - ]] && return 0
  while IFS=' ' read -r file form gate; do
    path="$roles/$file"
    echo "$file"
    case "$form" in
      file) printf '//! A test of the self-test.\n#![cfg(%s)]\n\n#[test]\nfn gated() {}\n' \
        "$(roles_gate "$gate")" > "$path" ;;
      item) printf '//! A test of the self-test.\n\n#[cfg(%s)]\n#[test]\nfn gated() {}\n' \
        "$(roles_gate "$gate")" > "$path" ;;
      module)
        step="$(basename "$file" .rs)_support"
        mkdir -p "$(dirname "$path")/$step"
        echo "$(dirname "$file")/$step"
        printf '//! A test of the self-test.\n\nmod %s;\n\n#[test]\nfn gated() {}\n' "$step" \
          > "$path"
        printf '#[cfg(%s)]\npub fn gated() {}\n' "$(roles_gate "$gate")" \
          > "$(dirname "$path")/$step/mod.rs" ;;
      plain) printf '//! A test of the self-test.\n\n#[test]\nfn plain() {}\n' > "$path" ;;
      stale)
        cat >> "$path" << 'STALE'

#[cfg(all(test, not(feature = "php-hub")))]
mod stale_ticket_14 {
    use clap::Parser;

    use super::Cli;

    // A build without the PHP hub's support offers none of the commands of the PHP mesh.
    #[test]
    fn a_build_without_the_php_hub_offers_no_command_of_the_php_mesh() {
        for command in ["migrate-php", "csr", "certificate", "trust"] {
            let Err(error) = Cli::try_parse_from(["imedge", command]) else {
                panic!("{command} is offered");
            };
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::InvalidSubcommand,
                "{command}: {error}"
            );
        }
    }
}
STALE
        ;;
      *) echo "fixture table: no form '$form'" >&2; exit 2 ;;
    esac
  done <<< "${1//; /$'\n'}"
}

# The test the form stale puts back, which a run that stops at 'roles' names as failed.
stale_test=a_build_without_the_php_hub_offers_no_command_of_the_php_mesh
TABLE="$ROOT/scripts/fixtures/check-build-roles.txt"
while IFS= read -r line; do
  [[ -n "$line" && "$line" != '#'* ]] || continue
  IFS=$'\x1f' read -r stop field name change <<< "${line// | /$'\x1f'}"
  case "$stop" in
    roles) label="Tests of each role" real="--no-default-features" ;;
    release) label="Static release binaries" real="" ;;
    *) echo "fixture table: '$name' stops at no step '$stop'" >&2; exit 2 ;;
  esac
  # Not in a subshell, so that an error of the table stops the self-test.
  roles_change "$change" > "$work/roles-changed"
  mapfile -t changed < "$work/roles-changed"
  (cd "$roles" && cargo fmt --all)
  out="$(PATH="$work/roles-bin:$path" FAKE_REAL_TEST="$real" bash "$CHECK" --root "$roles" 2>&1)"
  rc=$?
  for file in "${changed[@]}"; do
    rm -rf "${roles:?}/$file"
    [[ ! -e "$ROOT/$file" ]] || cp "$ROOT/$file" "$roles/$file"
  done
  if ((rc == 1)) && [[ "$out" == *"check-build: $label failed"* ]] && table_holds "$out" "$field" \
    && { [[ "$stop" != roles ]] \
      || grep -qE "^test stale_ticket_14::$stale_test \.\.\. FAILED$" <<< "$out"; }; then
    passed=$((passed + 1))
    continue
  fi
  failed=$((failed + 1))
  echo "FAIL: $name (expected exit 1 at '$label' with '$field'; got $rc)" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$out" >&2
done < "$TABLE"

# Each cargo test of the hub alone follows a build of the edge's program with its default
# features, and no other build of the edge between: the hub's tests run that program from the one
# place every build of the edge puts its program (ticket 06 of revision-2026-12-10). The log names
# each cargo command of a run of the workspace as it stands, in order.
: > "$work/roles-log"
out="$(PATH="$work/roles-bin:$path" FAKE_LOG="$work/roles-log" bash "$CHECK" --root "$roles" 2>&1)"
order="$(awk '
  $1 != "build" && $1 != "test" { next }
  / --workspace / { edge = 1; next }
  / -p imedge-node / { edge = ($0 == "build -p imedge-node --locked"); next }
  $1 == "test" && / -p imedge-hub / && !edge { print; bad = 1 }
  END { exit bad }' "$work/roles-log")"
rc=$?
if ((rc == 0)) && [[ "$out" == *"[build/roles:edge]"* ]] && grep -q -- '-p imedge-hub' "$work/roles-log"; then
  passed=$((passed + 1))
else
  failed=$((failed + 1))
  echo "FAIL: the hub's tests of each role follow a build of the edge's program; not so before:" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$order" >&2
  [[ "$out" == *"[build/roles:edge]"* ]] || echo "    no line ends in [build/roles:edge]" >&2
  grep -q -- '-p imedge-hub' "$work/roles-log" || echo "    no cargo command of imedge-hub ran" >&2
  while IFS= read -r l; do printf '    | %s\n' "$l"; done <<< "$out" >&2
fi

# The cases of scripts/fixtures/check-build-log.txt hold the log of a failing step and the step
# Tests, which names every failing test, and the notices of tests that check nothing. Their cargo
# fails the commands FAKE_FAIL names, hands the cargo test of the step Tests to cargo for the crate
# checkbuild-fail alone, and passes the rest as the cargo of the static release cases does. Where
# FAKE_ROLE_NOTICE holds '<package> <line>', each cargo test of that package that runs tests prints
# what cargo and libtest print for a test prints_in_<package> of a binary <package> that printed
# the line and passed: its output only with libtest's --show-output, as libtest does.
mkdir -p "$work/log-bin"
cat > "$work/log-bin/cargo" << FAKE
#!/usr/bin/env bash
if [[ " \${FAKE_FAIL:-} " == *" \$1 "* ]]; then
  echo "the self-test fails cargo \$1" >&2
  exit 1
fi
binary="\${FAKE_ROLE_NOTICE%% *}" notice="\${FAKE_ROLE_NOTICE#* }"
if [[ "\$1" == test && -n "\${FAKE_ROLE_NOTICE:-}" && " \$* " == *" -p \$binary "* \\
  && " \$* " != *" --no-run "* ]]; then
  echo "     Running tests/\$binary.rs (target/debug/deps/\$binary-0123456789abcdef)" >&2
  printf '\nrunning 1 test\ntest prints_in_%s ... ok\n\n' "\$binary"
  if [[ " \$* " == *" --show-output "* ]]; then
    printf 'successes:\n\n---- prints_in_%s stdout ----\n%s\n\n\n' "\$binary" "\$notice"
    printf 'successes:\n    prints_in_%s\n\n' "\$binary"
  fi
  echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
  exit 0
fi
if [[ "\$1" == test && " \$* " == *" --workspace "* ]]; then
  args=()
  for arg in "\$@"; do
    if [[ "\$arg" == --workspace ]]; then args+=(-p checkbuild-fail); else args+=("\$arg"); fi
  done
  exec "$real_cargo" "\${args[@]}"
fi
exec "$work/static-bin/cargo" "\$@"
FAKE
chmod +x "$work/log-bin/cargo"
logs="$(workspace log)"
(cd "$logs" && cargo fetch --locked --quiet)
mkdir -p "$logs/crates/checkbuild-fail/src"
printf '%s\n' '[package]' 'name = "checkbuild-fail"' 'version = "1.0.0"' 'edition = "2024"' \
  'license = "MIT"' 'publish = false' > "$logs/crates/checkbuild-fail/Cargo.toml"
echo "//! A crate of the self-test." > "$logs/crates/checkbuild-fail/src/lib.rs"
(cd "$logs" && cargo update --workspace --offline --quiet)
failure_log="$logs/.scratch/check-build-failure.log"
tests_log="$logs/.scratch/check-build-tests.log"

TABLE="$ROOT/scripts/fixtures/check-build-log.txt"
while IFS= read -r line; do
  [[ -n "$line" && "$line" != '#'* ]] || continue
  IFS=$'\x1f' read -r stop field name change <<< "${line// | /$'\x1f'}"
  [[ "$change" != *$'\x1f'* ]] \
    || { echo "fixture table: '$name' has more than four fields" >&2; exit 2; }
  case "$stop" in
    tests) label="Tests" want=1 ;;
    roles) label="Tests of each role" want=1 ;;
    clippy) label="Lints (clippy)" want=1 ;;
    pass) label="" want=0 ;;
    *) echo "fixture table: '$name' stops at no step '$stop'" >&2; exit 2 ;;
  esac
  rm -rf "$logs/crates/checkbuild-fail/tests"
  fail="" binaries=() printing=() failing=() role="" run_path="$work/log-bin:$path"
  if [[ "$change" != - ]]; then
    while IFS=' ' read -r kind what rest; do
      # prints, fails, and role take a line, the other steps none
      takes=""
      [[ "$kind" != prints && "$kind" != fails && "$kind" != role ]] || takes=line
      if [[ -z "$what" || ( -n "$takes" && -z "$rest" ) || ( -z "$takes" && -n "$rest" ) ]]; then
        echo "fixture table: no step '$kind $what $rest'" >&2
        exit 2
      fi
      case "$kind" in
        test)
          mkdir -p "$logs/crates/checkbuild-fail/tests"
          printf '//! A test of the self-test.\n\n#[test]\nfn fails_in_%s() {\n    panic!();\n}\n' \
            "$what" > "$logs/crates/checkbuild-fail/tests/$what.rs"
          binaries+=("$what") ;;
        prints)
          mkdir -p "$logs/crates/checkbuild-fail/tests"
          printf '//! A test of the self-test.\n\n#[test]\nfn prints_in_%s() {\n    eprintln!("%s");\n}\n' \
            "$what" "$rest" > "$logs/crates/checkbuild-fail/tests/$what.rs"
          printing+=("$what") ;;
        fails)
          mkdir -p "$logs/crates/checkbuild-fail/tests"
          printf '//! A test of the self-test.\n\n#[test]\nfn fails_in_%s() {\n    println!("%s");\n    panic!("the panic of fails_in_%s");\n}\n' \
            "$what" "$rest" "$what" > "$logs/crates/checkbuild-fail/tests/$what.rs"
          binaries+=("$what") failing+=("$what") ;;
        role) role="$what $rest" printing+=("$what") ;;
        fail) fail+=" $what" ;;
        path)
          [[ "$what" == sbin-less ]] \
            || { echo "fixture table: no path '$what' in '$name'" >&2; exit 2; }
          run_path="$work/log-bin:$(tr : '\n' <<< "$path" | grep -v sbin | paste -sd:)"
          # The case needs a tool of /usr/sbin alone, which no other directory of the PATH holds.
          if [[ ! -x /usr/sbin/nologin ]] || PATH="$run_path" type -P nologin > /dev/null; then
            echo "self-test: '$name' needs /usr/sbin/nologin and no other nologin" >&2
            exit 2
          fi
          ;;
        *) echo "fixture table: no step '$kind' in '$name'" >&2; exit 2 ;;
      esac
    done <<< "${change//; /$'\n'}"
  fi
  before="$(cat "$failure_log" 2> /dev/null)"
  out="$(PATH="$run_path" FAKE_FAIL="$fail" FAKE_ROLE_NOTICE="$role" \
    bash "$CHECK" --root "$logs" 2>&1)"; rc=$?
  # what is wrong with the run, or nothing where the case holds
  wrong=""
  ((rc == want)) || wrong="exit $rc"
  table_holds "$out" "$field" || wrong+=" no '$field'"
  # All the output of a failing test stays on the terminal, its panic too.
  for binary in "${failing[@]}"; do
    grep -qF -- "the panic of fails_in_$binary" <<< "$out" \
      || wrong+=" no panic of fails_in_$binary on the terminal"
  done
  # The output of a test that passed lies in the log of the run's tests, not on the terminal.
  for binary in "${printing[@]}"; do
    grep -qx -- "---- prints_in_$binary stdout ----" "$tests_log" 2> /dev/null \
      || wrong+=" no output of prints_in_$binary in the log of the tests"
    ! grep -qx -- "---- prints_in_$binary stdout ----" <<< "$out" \
      || wrong+=" the output of prints_in_$binary on the terminal"
  done
  if ((want == 0)); then
    [[ "$(cat "$failure_log" 2> /dev/null)" == "$before" ]] || wrong+=" a changed log"
    for file in "$logs"/.scratch/check-build*; do
      [[ ! -e "$file" || "$file" == "$failure_log" || "$file" == "$tests_log" ]] \
        || wrong+=" a file ${file##*/}"
    done
  else
    [[ "${out##*$'\n'}" == "check-build: $label failed"*"$failure_log [build/step:failed]" ]] \
      || wrong+=" a last line that names no log"
    step_out="$(sed -n "/^==> ${label//[()]/.}\$/,/^check-build: \"${label//[()]/.}\" took /p" \
      <<< "$out" | sed '$d')"
    [[ -n "$step_out" && "$(cat "$failure_log" 2> /dev/null)" == "$step_out" ]] \
      || wrong+=" a log that is not the step's output"
    for binary in "${binaries[@]}"; do
      grep -qx "test fails_in_$binary ... FAILED" "$failure_log" 2> /dev/null \
        || wrong+=" no failing test fails_in_$binary"
    done
    [[ -z "$fail" ]] || grep -qF "the self-test fails cargo" "$failure_log" 2> /dev/null \
      || wrong+=" no stderr in the log"
  fi
  if [[ -z "$wrong" ]]; then
    passed=$((passed + 1))
    continue
  fi
  failed=$((failed + 1))
  echo "FAIL: $name (expected exit $want with '$field'; got$wrong)" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$out" >&2
done < "$TABLE"

summary "Build script self-test"
