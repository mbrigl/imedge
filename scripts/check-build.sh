#!/usr/bin/env bash
#
# The build script of the Rust workspace: the build, test, and lint commands of the toolchain ADR
# (clauses 5 to 8 of OPS-cargo-tests-name-all-failures), the test command with --no-fail-fast,
# and the dependency gates of SEC-no-system-libraries.
#
# It runs, in this order, and stops at the first step that fails:
#   0. the C headers of musl for aarch64       present, from musl-dev:arm64, named on a line that
#                                              ends in [build/musl:headers]
#                                              (OPS-devcontainer-carries-arm64-musl-headers §9)
#   1. cargo fmt --check                       formatting
#   2. cargo deny check                        advisories, licences, sources, and the banned crates
#   3. cargo tree -i cc                        only ring and libsqlite3-sys compile C code
#  3b. cargo tree with features                SQLite only from the source libsqlite3-sys bundles,
#                                              and no feature that loads extensions; nor
#                                              LIBSQLITE3_SYS_USE_PKG_CONFIG, which links a system
#                                              SQLite whatever the features; each named on a line
#                                              that ends in [build/sqlite:<reason>]
#                                              (SEC-no-system-libraries §3,
#                                              DAT-central-store-own-schema §14, §15)
#   4. cargo tree of each composition crate    neither the edge's imedge-node nor the hub's
#                                              imedge-hub depends on the other, or on an adapter
#                                              only the other role wires
#                                              (ARC-roles-and-protocol-crates §10), each named on a
#                                              line that ends in [build/roles:apart]
#  4b. cargo tree of the hub without mysql     the hub built without its feature mysql holds no
#                                              MySQL client, no MySQL adapter, and no crate of the
#                                              PHP schema, each named on a line that ends in
#                                              [build/mysql:default]
#                                              (DAT-mysql-mode-ends-with-rest §1,
#                                              ARC-php-schema-in-shared-crate §8)
#  4c. cargo tree of each release build        no crate of the workspace is built with its feature
#                                              testing, which holds the hooks for tests alone
#                                              (docs/CONVENTIONS.md), each named on a line that
#                                              ends in [build/testing:release]
#   5. cargo clippy … -D warnings              lints, the maintainability sensors among them, and
#                                              the calls clippy.toml disallows: a queue or a
#                                              read without a bound, each named on a line that
#                                              ends in [build/bounds:unbounded], and a write of
#                                              async-snmp to a device, named on a line that ends
#                                              in [build/device:write]
#   6. cargo build --workspace --locked
#   7. cargo test --workspace --locked         the tests, the structural test of the shape too,
#      --no-fail-fast                          past a failing test binary, so that the step names
#                                              every failing test; so do the tests of step 8. A
#                                              test that checks nothing fails the step where the
#                                              tools its notice names are installed, and is
#                                              reported otherwise (see cargo_test)
#   8. cargo test per role                     each composition crate alone, with the features
#                                              of its own build rather than the workspace's: the
#                                              edge with the support of the PHP hub, the edge
#                                              without the feature php-hub, linted too, so that
#                                              the support stays one the node can leave out, the
#                                              edge with the feature bench of the benchmark,
#                                              linted too (no release build carries it), the
#                                              hub, and the hub with its feature mysql, linted
#                                              too; and the PKI adapter with the build variable
#                                              IMEDGE_ROLES_OID_BASE set to another base;
#                                              before the hub, the edge's program with its
#                                              default features, which the hub's tests run. Each
#                                              runs only the tests its features change, as
#                                              role_tests says; step 7 runs every test
#   9. cargo build --release for the musl targets of x86_64 and aarch64 of each binary of a
#      release (RELEASE_BINARIES), and of the hub with its feature mysql, and ldd and readelf on
#      each: no shared library, no program interpreter, and no method node.wait, which only
#      debug builds offer (API-icinga-via-compat-adapter §5); with --static-release on every run,
#      else only when what the build depends on changed since the step last passed (see below)
# Every step runs with PROTOC set to a file that does not exist, so that a build script that calls
# protoc fails whether or not the runner has one: the schema of the hub link compiles through
# protox alone (OPS-one-crate-per-port §13).
# The cheap gates run first, so a banned crate fails before anything compiles. Each step, when
# it ends, prints its label and the whole seconds it ran, as `nuc gate` prints its checks'.
# The step that fails leaves its whole output in .scratch/check-build-failure.log, which git
# ignores, and the run's last line names that log: the git hooks print the output of a check only
# to a terminal, which a session may cut. The output of the run's cargo tests, with what each test
# that passed printed, lies in .scratch/check-build-tests.log, which git ignores too.
#
# The static release step decides Q-2 for the release binaries. The bundled SQLite is compiled
# without the loading of extensions everywhere, by LIBSQLITE3_FLAGS in .cargo/config.toml; the
# tests of the SQLite adapter hold that.
#
# The static release step is the slowest of the script, and what it decides of Q-2 moves with the
# dependencies: the gates of steps 3 to 4c decide most of it from the dependency graph in seconds.
# Its check that no release binary offers node.wait moves with the code; a local run that skips the
# step leaves that to CI. CI runs the step on every run, by CHECK_BUILD_CI. A run without it and
# without --static-release, as nuc gate makes it locally, builds the release binaries
# only when what they depend on differs from what it was at the step's last pass in the same target
# directory: a Cargo.toml, Cargo.lock, a build.rs, a file under .cargo/, rust-toolchain.toml, what
# of this script the step runs, or the variables of the build in the environment. What of this
# script the step runs is its functions and the settings they read, whose names RELEASE_FUNCTIONS
# and RELEASE_SETTINGS list by hand: a function or a setting the step comes to read joins its list.
# The variables of the build are every exported variable whose name RELEASE_ENVIRONMENT matches, the
# exports of this script and those the run inherits alike, such as RUSTFLAGS, CFLAGS_<target>, or
# the TARGET_ and HOST_ forms cc reads, such as TARGET_CFLAGS; a variable no build reads, such as
# RUST_BACKTRACE or HOSTNAME, is left out. Their names are sorted bytewise (LC_ALL=C), so that a run
# under another locale finds the same digest. An edit elsewhere in this script, a comment included,
# keeps the stamp. A stamp in the target directory holds the digest of those files, which git tracks
# or would track, of those definitions, and of those variables, at that pass. A run that skips the
# step says so on a line that ends in [build/release:skipped]. A root that is no git repository has
# no such list, and its run builds every time.
#
# With --install, a last step installs the x86_64 release binaries with scripts/check-install.sh in
# a container of each image of INSTALL_IMAGES, the hub built with its feature mysql among them. It
# needs docker, which the Dev Container has not.
# CHECK_BUILD_CI, set to a value that is not empty, turns --static-release and --install on: the
# workflow of CI sets it, which the self-test of the workflows' shell check holds. The [[check]]
# table of nuc.toml runs the script with the same words locally and in CI, and the variable of the
# step's env reaches it there.
#
# Verifies: Q-2, SEC-no-system-libraries, API-icinga-via-compat-adapter
# Verifies: DAT-central-store-own-schema, OPS-devcontainer-carries-arm64-musl-headers
# Verifies: OPS-one-crate-per-port, DAT-mysql-mode-ends-with-rest
#
# Needs the toolchain of rust-toolchain.toml through rustup, cargo-deny, clang, the C headers of
# musl for aarch64 (musl-dev:arm64, in AARCH64_MUSL_INCLUDE), ldd, and readelf.
#
# Usage:
#     scripts/check-build.sh [--root <dir>] [--static-release] [--install]
# Exit code 0 when every step passes, 1 when one fails, 2 on an unknown argument.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-build.sh [--root <dir>] [--static-release] [--install]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
always_release=0 install=0
[[ "${1:-}" == --static-release ]] && { always_release=1; shift; }
[[ "${1:-}" == --install ]] && { install=1; shift; }
[[ -n "${CHECK_BUILD_CI:-}" ]] && always_release=1 install=1
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

RELEASE_TARGETS=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)
# No build may call protoc (OPS-one-crate-per-port §13): a build script that does finds none.
export PROTOC=/nonexistent/protoc-is-not-used
# ring and the bundled SQLite compile C code; for aarch64 musl, clang cross-compiles it
# (.cargo/config.toml). The binutils ar archives its objects, since it reads any little-endian
# ELF. SQLite includes the headers of the C library: clang reads those of musl-dev:arm64 and its
# own, and never the host's glibc headers (OPS-devcontainer-carries-arm64-musl-headers §8).
export CC_aarch64_unknown_linux_musl="${CC_aarch64_unknown_linux_musl:-clang}"
AARCH64_MUSL_INCLUDE="${AARCH64_MUSL_INCLUDE:-/usr/include/aarch64-linux-musl}"
clang_include="$(clang -print-resource-dir 2> /dev/null)/include"
export CFLAGS_aarch64_unknown_linux_musl="${CFLAGS_aarch64_unknown_linux_musl:-"-nostdinc -isystem $clang_include -isystem $AARCH64_MUSL_INCLUDE"}"
# The binaries of a release, each as <package>:<binary>: the edge node and the comparison of the
# shadow operation, which an installation runs (README, Installing the node), and the hub
# (ARC-roles-and-protocol-crates §10). Keep imedge first: the self-test's case of a dynamic
# comparison binary expects imedge built and checked before it.
RELEASE_BINARIES=(imedge-node:imedge imedge-hub:imedge-hub
  imedge-adapter-php-hub:imedge-shadow-compare)

# The composition crate of each role (ARC-roles-and-protocol-crates §10), and the adapters only that
# role wires: the collectors, the state store, the peer link to the PHP hub, and the edge's side
# of the hub link of an edge node (§6), and those of the hub: the central inventory in SQLite, the
# admin socket, the hub's side of the hub link (API-hub-link-protocol §16), the REST
# interface (API-versioned-rest-management), the Icinga ingest, and its export to ClickHouse. Each
# adapter joins its list with the ticket that makes it.
EDGE_CRATE=imedge-node
HUB_CRATE=imedge-hub
EDGE_ONLY_ADAPTERS=(imedge-adapter-icmp imedge-adapter-snmp imedge-adapter-tcp
  imedge-adapter-store imedge-adapter-php-hub imedge-adapter-hub-link)
HUB_ONLY_ADAPTERS=(imedge-adapter-sqlite imedge-adapter-admin imedge-adapter-node-link
  imedge-adapter-rest imedge-adapter-icinga imedge-adapter-clickhouse imedge-adapter-php-mysql)

# The integration tests a build of a role runs besides its unit tests and the tests whose code
# names the feature the build turns on or off (gated_tests), each list with its reason. Each name
# is a test target; one that names none fails the step, since cargo refuses it.
# - The edge without its feature php-hub: the tests that start the program over the hub link
#   alone, which is what a build without the feature exists for.
EDGE_LEAN_TESTS=(rust_hub_link renewal hub_link_certificates)
# - The edge alone, with its default features: the trap path through async-snmp, which the edge
#   alone builds without the feature agent the workspace unifies in.
EDGE_ALONE_TESTS=(traps)
# - The hub with its feature mysql: the hub as systemd runs it, started and stopped in the SQLite
#   mode of the build with the feature (DAT-mysql-mode-ends-with-rest, Consequences).
HUB_MYSQL_TESTS=(service)

# The crates a hub built without its feature mysql must not hold (DAT-mysql-mode-ends-with-rest
# §1, ARC-php-schema-in-shared-crate §8): the MySQL clients of crates.io, the MySQL adapter, and
# the shared crate of the PHP schema.
MYSQL_CRATES=(sqlx-mysql mysql mysql_async mysql_common imedge-adapter-php-mysql imedge-php-schema)
# The target directory of the release build of the hub with its feature mysql, apart from the
# default build's, so that the release binary of the hub stays the one without the feature.
MYSQL_TARGET_DIR="${CARGO_TARGET_DIR:-target}/mysql"
# The distributions the specification names, as the images --install installs in: one image per
# family where the versions do not differ in what the installation uses, both versions where they
# may. SUSE Linux Enterprise is covered by openSUSE Leap, and RHEL by Alma Linux, which have free
# images.
INSTALL_IMAGES=(debian:12 ubuntu:22.04 ubuntu:24.04 opensuse/leap:15 almalinux:8 almalinux:9)
# The files the static release step depends on, as pathspecs of git (see the header); the
# functions and the settings of this script it runs, kept by hand, whose definitions its digest
# takes in place of the whole script; the names of the exported variables a build reads, those of
# cargo, rustc, and cc, its TARGET_ and HOST_ forms among them, as a regular expression; and the
# stamp of its last pass.
RELEASE_INPUTS=(':(glob)**/Cargo.toml' ':(glob)**/Cargo.lock' ':(glob)**/build.rs' .cargo
  rust-toolchain.toml)
RELEASE_FUNCTIONS=(release_digest static_release static_binary)
RELEASE_SETTINGS=(RELEASE_INPUTS RELEASE_FUNCTIONS RELEASE_SETTINGS RELEASE_ENVIRONMENT
  RELEASE_TARGETS RELEASE_BINARIES HUB_CRATE MYSQL_TARGET_DIR)
RELEASE_ENVIRONMENT='^(CARGO|RUSTC|RUSTFLAGS|RUSTDOCFLAGS|RUSTUP_TOOLCHAIN|CC|CXX|CFLAGS'
RELEASE_ENVIRONMENT+='|CXXFLAGS|AR|LIBSQLITE3_|PROTOC|TARGET_|HOST_)'
RELEASE_STAMP="${CARGO_TARGET_DIR:-target}/check-build-static-release.stamp"

# The log of the last step that failed, the file each step writes its output to as it runs, and
# the log of the run's cargo tests with the output of the tests that passed (cargo_test).
FAILURE_LOG="$ROOT/.scratch/check-build-failure.log"
TESTS_LOG="$ROOT/.scratch/check-build-tests.log"
if ! mkdir -p "$ROOT/.scratch" \
  || ! step_log="$(mktemp "$ROOT/.scratch/check-build-step.XXXXXX")" \
  || ! : > "$TESTS_LOG"; then
  echo "check-build: cannot write the log of a step under $ROOT/.scratch" >&2
  exit 1
fi
trap 'rm -f "$step_log"' EXIT

# step <label> <command...> — run one step; stop the script when it fails. When the step ends,
# passed or failed, a line names it in quotes and the whole seconds it ran, before the key
# [build/step:seconds], so that a run shows which step costs what. The step's output, stderr
# included, goes to the terminal and to a file. When the step fails, the file becomes the log
# FAILURE_LOG, which the last line names before the key [build/step:failed], so that a session
# that keeps only the end of the output still finds the whole of it. A run that passes leaves the
# log of an earlier failure as it is.
step() {
  local label="$1" start=$SECONDS rc=0
  shift
  { echo "==> $label"; "$@"; } 2>&1 | tee "$step_log"
  rc="${PIPESTATUS[0]}"
  echo "check-build: \"$label\" took $((SECONDS - start)) s [build/step:seconds]"
  if ((rc != 0)); then
    mv -f "$step_log" "$FAILURE_LOG"
    echo "check-build: $label failed; its whole output is in $FAILURE_LOG [build/step:failed]" >&2
    exit 1
  fi
}

# musl_headers — fails when the C headers of musl for aarch64 are missing, naming the package that
# brings them (OPS-devcontainer-carries-arm64-musl-headers §9), before anything compiles.
musl_headers() {
  if [[ ! -f "$AARCH64_MUSL_INCLUDE/stdio.h" ]]; then
    echo "check-build: the C headers of musl for aarch64 are missing in $AARCH64_MUSL_INCLUDE;" \
      "install musl-dev:arm64 (OPS-devcontainer-carries-arm64-musl-headers)" \
      "[build/musl:headers]" >&2
    return 1
  fi
  echo "the C headers of musl for aarch64 lie in $AARCH64_MUSL_INCLUDE"
}

# only_ring_compiles_c — fails when a crate other than ring and libsqlite3-sys depends on cc, the
# crate that compiles C code in a build script (SEC-no-system-libraries §2). No crate on cc at all
# passes.
only_ring_compiles_c() {
  local out err rc others crate
  # Only stdout is the tree; cargo's notices on stderr, such as a lock wait, are no crates.
  err="$(mktemp)"
  out="$(cargo tree --workspace --locked --all-features --target all -e normal,build \
    -i cc --depth 1 --prefix none 2> "$err")"; rc=$?
  if ((rc != 0)); then
    if grep -q 'did not match any packages' "$err"; then
      rm -f "$err"
      echo "no crate compiles C code"
      return 0
    fi
    cat "$err" >&2
    rm -f "$err"
    return 1
  fi
  rm -f "$err"
  others="$(tail -n +2 <<< "$out" | awk '{print $1}' | sort -u | grep -vxE 'ring|libsqlite3-sys')"
  if [[ -n "$others" ]]; then
    echo "check-build: crates other than ring and libsqlite3-sys depend on cc and compile C code" \
      "(SEC-no-system-libraries §2):" >&2
    while IFS= read -r crate; do echo "  $crate"; done <<< "$others" >&2
    return 1
  fi
  echo "only ring and libsqlite3-sys compile C code"
}

# The features that load SQLite extensions, of sqlx-sqlite and of sqlx
# (DAT-central-store-own-schema §15), and those of libsqlite3-sys that link a system SQLite or
# SQLCipher in place of the bundled source (SEC-no-system-libraries §3).
SQLITE_LOADS_EXTENSIONS=(load-extension sqlite-load-extension)
SQLITE_LINKS_SYSTEM=(loadable_extension sqlcipher)

# sqlite_bundled — fails when SQLite would not be compiled from the source libsqlite3-sys bundles,
# or with a feature that loads extensions: LIBSQLITE3_SYS_USE_PKG_CONFIG in the environment or in
# .cargo/config.toml, which links a system SQLite whatever the features; a libsqlite3-sys without
# its feature bundled, or with one that links a system SQLite; any package with a feature that
# loads extensions. It reads every package with its features, for every target and every feature
# of the workspace. No libsqlite3-sys at all passes.
sqlite_bundled() {
  local tree err rc found=0 name features feature
  if [[ -v LIBSQLITE3_SYS_USE_PKG_CONFIG ]] \
    || grep -qs 'LIBSQLITE3_SYS_USE_PKG_CONFIG' .cargo/config.toml; then
    echo "check-build: LIBSQLITE3_SYS_USE_PKG_CONFIG links a system SQLite" \
      "(SEC-no-system-libraries §3) [build/sqlite:system]" >&2
    return 1
  fi
  # Only stdout is the tree; cargo's notices on stderr, such as a lock wait, are no crates.
  err="$(mktemp)"
  tree="$(cargo tree --workspace --locked --all-features --target all -e normal,build \
    --prefix none --format '{p} [{f}]' 2> "$err")"; rc=$?
  if ((rc != 0)); then
    cat "$err" >&2
    rm -f "$err"
    return 1
  fi
  rm -f "$err"
  while IFS= read -r line; do
    name="${line%% *}"
    [[ "$line" == *"["*"]"* ]] || continue
    features="${line#*\[}" features=",${features%%\]*},"
    if [[ "$name" == libsqlite3-sys && "$features" != *,bundled,* ]]; then
      echo "check-build: libsqlite3-sys is built without its bundled source" \
        "(SEC-no-system-libraries §3) [build/sqlite:unbundled]" >&2
      found=1
    fi
    for feature in "${SQLITE_LINKS_SYSTEM[@]}"; do
      [[ "$name" == libsqlite3-sys && "$features" == *",$feature,"* ]] || continue
      echo "check-build: libsqlite3-sys has the feature $feature, which links a system SQLite" \
        "(SEC-no-system-libraries §3) [build/sqlite:system]" >&2
      found=1
    done
    for feature in "${SQLITE_LOADS_EXTENSIONS[@]}"; do
      [[ "$features" == *",$feature,"* ]] || continue
      echo "check-build: $name has the feature $feature, which loads SQLite extensions" \
        "(DAT-central-store-own-schema §15) [build/sqlite:extensions]" >&2
      found=1
    done
  done <<< "$tree"
  ((found == 0)) || return 1
  echo "SQLite comes from the source libsqlite3-sys bundles, and loads no extension"
}

# roles_apart — fails when a composition crate depends, directly or through another crate, on the
# composition crate of the other role or on an adapter only the other role wires
# (ARC-roles-and-protocol-crates §10). It reads the normal and build dependencies with every feature
# on, for every target; a dev-dependency, which no program carries, is no such dependency.
roles_apart() {
  local crate other forbidden deps err rc found=0 dep
  local -a banned
  for crate in "$EDGE_CRATE" "$HUB_CRATE"; do
    if [[ "$crate" == "$EDGE_CRATE" ]]; then
      other=hub
      banned=("$HUB_CRATE" "${HUB_ONLY_ADAPTERS[@]}")
    else
      other=edge
      banned=("$EDGE_CRATE" "${EDGE_ONLY_ADAPTERS[@]}")
    fi
    # Only stdout is the tree; cargo's notices on stderr, such as a lock wait, are no crates.
    err="$(mktemp)"
    deps="$(cargo tree --locked -p "$crate" --all-features --target all -e normal,build \
      --prefix none 2> "$err")"; rc=$?
    if ((rc != 0)); then
      cat "$err" >&2
      rm -f "$err"
      return 1
    fi
    rm -f "$err"
    deps="$(awk '{print $1}' <<< "$deps" | sort -u)"
    for forbidden in "${banned[@]}"; do
      while IFS= read -r dep; do
        [[ "$dep" == "$forbidden" ]] || continue
        echo "check-build: $crate depends on $dep, which belongs to the role $other alone" \
          "[build/roles:apart]" >&2
        found=1
      done <<< "$deps"
    done
  done
  ((found == 0)) || return 1
  echo "imedge-node and imedge-hub stand apart"
}

# hub_without_mysql — fails when the hub built without its feature mysql depends, directly or
# through another crate, on a crate of MYSQL_CRATES. It reads the normal and build dependencies
# with the default features, for every target.
hub_without_mysql() {
  local deps err rc found=0 dep crate
  # Only stdout is the tree; cargo's notices on stderr, such as a lock wait, are no crates.
  err="$(mktemp)"
  deps="$(cargo tree --locked -p "$HUB_CRATE" --target all -e normal,build --prefix none \
    2> "$err")"; rc=$?
  if ((rc != 0)); then
    cat "$err" >&2
    rm -f "$err"
    return 1
  fi
  rm -f "$err"
  deps="$(awk '{print $1}' <<< "$deps" | sort -u)"
  for crate in "${MYSQL_CRATES[@]}"; do
    while IFS= read -r dep; do
      [[ "$dep" == "$crate" ]] || continue
      echo "check-build: $HUB_CRATE without its feature mysql depends on $dep" \
        "(DAT-mysql-mode-ends-with-rest §1) [build/mysql:default]" >&2
      found=1
    done <<< "$deps"
  done
  ((found == 0)) || return 1
  echo "$HUB_CRATE without its feature mysql holds no MySQL client"
}

# no_test_hooks — fails when a release build, as static_release builds each, turns on the feature
# testing of a crate of the workspace, an imedge-* crate or a protocol crate proto-* alike: every
# member that cargo tree --workspace lists. It reads the features each crate is built with along
# the normal and build dependencies, for every target; those of the dev-dependencies, which only
# tests build, do not count.
no_test_hooks() {
  local binary tree err rc found=0 build crate members
  local -a builds=("$HUB_CRATE --features=mysql") args
  local -A member=()
  for binary in "${RELEASE_BINARIES[@]}"; do builds+=("${binary%%:*}"); done
  err="$(mktemp)"
  members="$(cargo tree --locked --workspace --depth 0 --prefix none --format '{p}' 2> "$err")"
  rc=$?
  ((rc == 0)) || cat "$err" >&2
  rm -f "$err"
  ((rc == 0)) || return 1
  while IFS= read -r crate; do member[$crate]=1; done < <(awk 'NF {print $1}' <<< "$members")
  for build in "${builds[@]}"; do
    read -ra args <<< "$build"
    # Only stdout is the tree; cargo's notices on stderr, such as a lock wait, are no features.
    err="$(mktemp)"
    tree="$(cargo tree --locked -p "${args[@]}" --target all -e normal,build --prefix none \
      --format '{p}|{f}' 2> "$err")"; rc=$?
    ((rc == 0)) || cat "$err" >&2
    rm -f "$err"
    ((rc == 0)) || return 1
    while IFS= read -r crate; do
      [[ -n "$crate" && -n "${member[$crate]:-}" ]] || continue
      echo "check-build: the release build of $build turns on the feature testing of $crate" \
        "[build/testing:release]" >&2
      found=1
    done < <(sed -nE 's/^([^ ]+) [^|]*\|([^ ]+,)?testing(,[^ ]+)?( \(\*\))?$/\1/p' \
      <<< "$tree" | sort -u)
  done
  ((found == 0)) || return 1
  echo "no release build turns on a feature testing"
}

# lints — clippy over the workspace with -D warnings. When it fails, a second run in short form,
# which goes on past a crate that fails, names each call of a method clippy.toml disallows on a
# line of its own that ends in a key: a write of async-snmp to a device
# (SEC-collectors-only-read), or else a queue or a read without a bound. The second run checks
# again only the crates that failed.
lints() {
  # shellcheck disable=SC2016 # the backticks are clippy's quotes, not a command
  local found='^([^ :]+):([0-9]+):[0-9]+: error: use of a disallowed method `([^`]+)`.*'
  # shellcheck disable=SC2016
  local write='^([^ :]+):([0-9]+):[0-9]+: error: use of a disallowed method `(async_snmp::[^`]+)`.*'
  local writes='check-build: \1:\2 calls \3, which writes to a device [build/device:write]'
  local named='check-build: \1:\2 calls \3, which builds a queue or reads without a bound'
  cargo clippy --workspace --all-targets --locked -- -D warnings && return 0
  cargo clippy --workspace --all-targets --locked --keep-going --message-format=short \
    -- -D warnings 2>&1 \
    | sed -nE -e "s|$write|$writes|p;t" -e "s|$found|$named [build/bounds:unbounded]|p" \
    | sort -u >&2
  return 1
}

# role_tests — each composition crate built and tested alone, with the features of its own build
# rather than those the workspace unifies: the edge with the support of the PHP hub, as a node of
# step 1 carries it, and without it, linted too, the edge with the feature bench, and the hub.
# The step runs again only what its builds change; the step Tests runs every test once.
# - A build that turns a feature on or off runs the unit tests, whose code names the features,
#   the integration tests whose code names the feature (gated_tests), and those its list above
#   names.
# - A crate alone with its default features differs from the step Tests only by the features of
#   its dependencies that the workspace unifies in. Such a difference shows as a test that no
#   longer compiles, so every test target is built, and only the unit tests and the list above
#   run.
# A test without a gate whose result a feature changes through the code of src/ alone runs again
# only where its list above names it.
role_tests() {
  local -a lean bench mysql
  mapfile -t lean < <(gated_tests "$EDGE_CRATE" php-hub off "${EDGE_LEAN_TESTS[@]}")
  mapfile -t bench < <(gated_tests "$EDGE_CRATE" bench on)
  mapfile -t mysql < <(gated_tests "$HUB_CRATE" mysql on "${HUB_MYSQL_TESTS[@]}")
  echo "--- role edge"
  role_test -p "$EDGE_CRATE" --no-run || return 1
  role_test -p "$EDGE_CRATE" --lib --bins "${EDGE_ALONE_TESTS[@]/#/--test=}" || return 1
  echo "--- role edge without the feature php-hub"
  cargo clippy -p "$EDGE_CRATE" --locked --all-targets --no-default-features -- -D warnings \
    || return 1
  role_test -p "$EDGE_CRATE" --no-default-features --lib --bins "${lean[@]}" || return 1
  echo "--- feature bench"
  cargo clippy -p "$EDGE_CRATE" --locked --all-targets --features bench -- -D warnings \
    || return 1
  role_test -p "$EDGE_CRATE" --features=bench --lib --bins "${bench[@]}" || return 1
  edge_program || return 1
  echo "--- role hub"
  role_test -p "$HUB_CRATE" --no-run || return 1
  role_test -p "$HUB_CRATE" --lib --bins || return 1
  echo "--- role hub with the feature mysql"
  cargo clippy -p "$HUB_CRATE" --locked --all-targets --features mysql -- -D warnings || return 1
  role_test -p "$HUB_CRATE" --features=mysql --lib --bins "${mysql[@]}" || return 1
  echo "--- the roles extension under another base"
  # The build variable moves the OID of the roles extension; the PKI adapter's tests read it back
  # under that base. A target directory of its own keeps the default build's crates as they are.
  IMEDGE_ROLES_OID_BASE=1.2.3.4 CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/roles-base" \
    cargo_test -p imedge-adapter-pki --features testing || return 1
}

# edge_program — the edge's program target/debug/imedge with its default features, which the
# hub's tests run. The hub's tests ask cargo for it themselves and take what cargo finds fresh.
# This step builds it before them, so that a failed build of the edge shows here, on its own line,
# and not as a panic of each hub test that runs the program. The line ends in [build/roles:edge].
edge_program() {
  echo "check-build: cargo build -p $EDGE_CRATE for the hub's tests [build/roles:edge]"
  cargo build -p "$EDGE_CRATE" --locked
}

# role_test <args...> — cargo_test with the arguments, named first on a line that ends in
# [build/roles:tests], so that a run shows what each build of a role runs.
role_test() {
  echo "check-build: cargo test $* [build/roles:tests]"
  cargo_test "$@"
}

# The directories where a tool a notice names is looked for besides the PATH: those of the system's
# programs, which the PATH of a user may leave out, as Debian's leaves out mariadbd's.
TOOL_DIRS=(/usr/sbin /sbin)

# cargo_test <args...> — cargo test --locked --no-fail-fast with the arguments, with libtest's
# --show-output, which prints what each test that passed printed. A test that needs a tool and
# finds it missing prints a notice and passes outside CI, and cargo shows the output of a passing
# test to nobody (decision 10 of 2026-12-11). The whole output goes to TESTS_LOG; the terminal and
# the step's log get it without the sections of the tests that passed, as cargo test prints it
# without the option: from a line "successes:" up to the next "failures:" or "test result:". Once a
# binary's "failures:" is seen, nothing more of it is hidden, so a failing test that prints
# "successes:" keeps all its output on the terminal. Then each line of a test's output that ends
# in "this test checks nothing" is read (notices). With --no-run, no test runs, and there is
# nothing to read.
cargo_test() {
  local start rc
  if [[ " $* " == *" --no-run "* ]]; then
    cargo test --locked --no-fail-fast "$@"
    return
  fi
  start="$(wc -l < "$TESTS_LOG")"
  cargo test --locked --no-fail-fast "$@" -- --show-output 2>&1 | tee -a "$TESTS_LOG" \
    | awk '/^ +Running / { failing = 0 }
      hide && (/^failures:$/ || /^test result: /) { hide = 0 }
      /^failures:$/ { failing = 1 }
      !failing && /^successes:$/ { hide = 1; next }
      !hide { print; fflush() }'
  rc="${PIPESTATUS[0]}"
  tail -n "+$((start + 1))" "$TESTS_LOG" | notices || rc=1
  return "$rc"
}

# notices — reads the output of cargo test with --show-output on stdin, and each line of a test's
# output that ends in "this test checks nothing", the notice of a test that checks nothing. A notice
# "<tool> is not installed: …", "<tool> or <tool> is not installed: …", or "<tool>, <tool>, or
# <tool> is not installed: …" names the tools the test needs, every one of them. Where each lies on
# the PATH or in TOOL_DIRS, the test's own lookup missed one: a line names the test and the tools
# and ends in [build/tests:unchecked], and notices fails. Every other notice, a tool missing or a
# notice of another kind, such as one of `sudo -n`, a line reports by test and notice, ending in
# [build/tests:nothing]. A test is named by its name and its binary, the file of the line of cargo
# "Running …" before it without its hash; a notice before the first test header of a binary, which
# libtest did not capture, is named "a test" of that binary. Libtest prints nothing of a doc test
# that passed, so a doc test's notice is out of reach.
notices() {
  local line binary="" test="a test" tools tool dir found failed=0 here
  local -a names
  while IFS= read -r line; do
    if [[ "$line" =~ ^\ +Running\ .*\(([^()]*)\)$ ]]; then
      binary="${BASH_REMATCH[1]##*/}" binary="${binary%-*}" test="a test"
      continue
    fi
    if [[ "$line" =~ ^----\ (.+)\ stdout\ ----$ ]]; then
      test="the test ${BASH_REMATCH[1]}"
      continue
    fi
    [[ "$line" == *"this test checks nothing" ]] || continue
    names=()
    if [[ "$line" =~ ^(.+)\ is\ not\ installed:\  ]]; then
      tools="${BASH_REMATCH[1]//, or /,}" tools="${tools//, /,}" tools="${tools// or /,}"
      IFS=, read -ra names <<< "$tools"
      for tool in "${names[@]}"; do
        [[ "$tool" =~ ^[A-Za-z0-9._+-]+$ ]] || { names=(); break; }
      done
    fi
    found=$((${#names[@]} > 0))
    for tool in "${names[@]}"; do
      here=0
      while IFS= read -r -d: dir; do
        [[ -n "$dir" && -f "$dir/$tool" && -x "$dir/$tool" ]] && { here=1; break; }
      done <<< "$PATH:$(IFS=:; echo "${TOOL_DIRS[*]}"):"
      ((here)) || { found=0; break; }
    done
    if ((found)); then
      tools="${names[*]}"
      echo "check-build: $test of ${binary:-a test binary} prints \"$line\", but" \
        "every tool it names is installed: ${tools// /, }; its own lookup missed one" \
        "[build/tests:unchecked]" >&2
      failed=1
    else
      echo "check-build: $test of ${binary:-a test binary} checks nothing: \"$line\"" \
        "[build/tests:nothing]"
    fi
  done
  return "$failed"
}

# gated_tests <crate> <feature> <on|off> [name...] — the integration tests of the crate whose code
# names the feature, and then each name given, each once, as '--test=<name>'. A test is a file
# crates/<crate>/tests/<name>.rs, as cargo finds it. Its code is its file and the directories of
# the modules it declares on a line that starts with mod or pub mod; a module under #[path] is
# not read. A file whose first line #![cfg(...)] is the feature or its negation alone, and which
# the build thus leaves empty, is left out. A name in a comment or a string counts too: a test too
# many runs, and none is missed.
gated_tests() {
  local crate="$1" feature="$2" state="$3" dir="crates/$1/tests" file module empty
  local named="feature[[:space:]]*=[[:space:]]*\"$feature\""
  local -a code names=()
  shift 3
  empty="#![cfg(feature = \"$feature\")]"
  [[ "$state" == off ]] || empty="#![cfg(not(feature = \"$feature\"))]"
  for file in "$dir"/*.rs; do
    [[ -f "$file" ]] || continue
    [[ "$(grep -m1 '^#!\[cfg(' "$file")" != "$empty" ]] || continue
    code=("$file")
    while IFS= read -r module; do
      [[ ! -d "$dir/$module" ]] || code+=("$dir/$module")
    done < <(sed -nE 's/^(pub(\([a-z]+\))? )?mod ([a-z0-9_]+);.*/\3/p' "$file")
    grep -rqE "$named" "${code[@]}" && names+=("$(basename "$file" .rs)")
  done
  for name in "${names[@]}" "$@"; do echo "--test=$name"; done | awk '!seen[$0]++'
}

# release_digest — the digest of what the static release step depends on: the files of
# RELEASE_INPUTS, each path with its content; the definitions of RELEASE_FUNCTIONS and
# RELEASE_SETTINGS as bash prints them, without comments; and each exported variable whose name
# RELEASE_ENVIRONMENT matches, by name. Prints nothing when the root is no git repository.
release_digest() {
  local files name
  files="$(git ls-files -co --exclude-standard -- "${RELEASE_INPUTS[@]}" 2> /dev/null)" || return 0
  {
    sort -u <<< "$files" | while IFS= read -r file; do
      [[ -f "$file" ]] && printf '%s %s\n' "$file" "$(sha256sum < "$file")"
    done
    declare -f "${RELEASE_FUNCTIONS[@]}"
    declare -p "${RELEASE_SETTINGS[@]}"
    for name in $(compgen -e | LC_ALL=C sort); do
      [[ ! "$name" =~ $RELEASE_ENVIRONMENT ]] || declare -p "$name"
    done
  } | sha256sum | cut -d' ' -f1
}

# static_release — each release binary an installation runs, for each musl target, and the hub
# built with its feature mysql (DAT-mysql-mode-ends-with-rest §8), links no shared library
# (SEC-no-system-libraries §1), and holds no name of node.wait. ldd reads the x86_64 binaries;
# readelf reads all, since ldd cannot run a binary of another architecture. Without
# --static-release, it skips when the stamp of its last pass holds the digest of today's inputs.
static_release() {
  local target entry bin dynamic digest
  digest="$(release_digest)"
  if ((!always_release)) && [[ -n "$digest" ]] \
    && [[ "$(cat "$RELEASE_STAMP" 2> /dev/null)" == "$digest" ]]; then
    echo "check-build: skipped the static release binaries for x86_64 and aarch64, the hub" \
      "with its feature mysql among them: no file they depend on, no definition of this script" \
      "the step runs, and no variable of the build changed since they last passed in" \
      "${CARGO_TARGET_DIR:-target}; CI builds them on every run, and --static-release builds" \
      "them here [build/release:skipped]"
    return 0
  fi
  for target in "${RELEASE_TARGETS[@]}"; do
    for entry in "${RELEASE_BINARIES[@]}"; do
      cargo build --release --locked --target "$target" -p "${entry%%:*}" --bin "${entry#*:}" \
        || return 1
      bin="${CARGO_TARGET_DIR:-target}/$target/release/${entry#*:}"
      static_binary "$bin" || return 1
    done
    CARGO_TARGET_DIR="$MYSQL_TARGET_DIR" cargo build --release --locked --target "$target" \
      -p "$HUB_CRATE" --bin imedge-hub --features mysql || return 1
    static_binary "$MYSQL_TARGET_DIR/$target/release/imedge-hub" || return 1
  done
  [[ -n "$digest" ]] || return 0
  mkdir -p "$(dirname "$RELEASE_STAMP")" && echo "$digest" > "$RELEASE_STAMP"
}

# static_binary <path> — the binary links no shared library, names no program interpreter, and
# offers no node.wait.
static_binary() {
  local bin="$1" dynamic
  dynamic="$(ldd "$bin" 2>&1)"
  if ! grep -qE 'statically linked|not a dynamic executable' <<< "$dynamic"; then
    echo "check-build: ldd finds shared libraries in $bin:" >&2
    echo "$dynamic" >&2
    return 1
  fi
  if grep -q '(NEEDED)' <<< "$(readelf -d "$bin")" \
    || grep -q 'INTERP' <<< "$(readelf -lW "$bin")"; then
    echo "check-build: $bin names a shared library or a program interpreter" >&2
    return 1
  fi
  if grep -qaF 'node.wait' "$bin"; then
    echo "check-build: $bin offers node.wait, which only debug builds offer" >&2
    return 1
  fi
  echo "$bin links no shared library and offers no node.wait"
}

# installations — the release binaries installed in a container of each image. Each image is tried,
# also after one that failed. The hub is the one built with its feature mysql, whose command compare
# the daily comparison of the shadow operation runs.
installations() {
  local dir image failed=0 target=x86_64-unknown-linux-musl
  dir="$(mktemp -d)" && chmod 755 "$dir" || return 1
  cp "${CARGO_TARGET_DIR:-target}/$target/release/imedge" \
    "${CARGO_TARGET_DIR:-target}/$target/release/imedge-shadow-compare" \
    "$MYSQL_TARGET_DIR/$target/release/imedge-hub" "$dir/" || failed=1
  if ((!failed)); then
    for image in "${INSTALL_IMAGES[@]}"; do
      bash scripts/check-install.sh --image "$image" --release "$dir" || failed=1
    done
  fi
  rm -rf "$dir"
  return "$failed"
}

step "C headers of musl for aarch64" musl_headers
step "Formatting" cargo fmt --all --check
step "Dependency gates (cargo deny)" cargo deny check
step "Only ring and libsqlite3-sys compile C code" only_ring_compiles_c
step "SQLite bundled, without extensions" sqlite_bundled
step "Composition crates apart" roles_apart
step "The hub without its feature mysql holds no MySQL client" hub_without_mysql
step "No release build with the hooks for tests" no_test_hooks
step "Lints (clippy)" lints
step "Build" cargo build --workspace --locked
step "Tests" cargo_test --workspace
step "Tests of each role" role_tests
step "Static release binaries" static_release
if ((install)); then step "Installation in each distribution" installations; fi
echo "Build, tests, lints, and dependency gates passed."
