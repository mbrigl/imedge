#!/usr/bin/env bash
#
# The build script of the Rust workspace: the build, test, and lint commands of the toolchain ADR
# (clauses 5 to 8 of OPS-rust-stable-cargo) and the dependency gates of SEC-no-system-libraries.
#
# It runs, in this order, and stops at the first step that fails:
#   1. cargo fmt --check                       formatting
#   2. cargo deny check                        advisories, licences, sources, and the banned crates
#   3. cargo tree -i cc                        only ring compiles C code, narrower than the ADR
#                                              until the hub needs SQLite
#   4. cargo tree of each composition crate    neither the edge's imedge-node nor the hub's
#                                              imedge-hub depends on the other, or on an adapter
#                                              only the other role wires
#                                              (ARC-roles-by-composition §5), each named on a
#                                              line that ends in [build/roles:apart]
#   5. cargo clippy … -D warnings              lints, the maintainability sensors among them, and
#                                              the calls clippy.toml disallows: a queue or a
#                                              read without a bound, each named on a line that
#                                              ends in [build/bounds:unbounded], and a write of
#                                              async-snmp to a device, named on a line that ends
#                                              in [build/device:write]
#   6. cargo build --workspace --locked
#   7. cargo test --workspace --locked         the tests, the structural test of the shape too
#   8. cargo test per role                     each composition crate alone, with the features
#                                              of its own build rather than the workspace's: the
#                                              edge with the support of the PHP hub, the edge
#                                              without the feature php-hub, linted too, so that
#                                              the support stays one the node can leave out, the
#                                              edge with the feature bench of the benchmark,
#                                              linted too (no release build carries it), and the
#                                              hub
#   9. cargo build --release for the musl targets of x86_64 and aarch64 of each binary of a
#      release (RELEASE_BINARIES), and ldd and readelf on each: no shared library, no
#      program interpreter, and no method node.wait, which only debug builds offer
#      (API-icinga-via-compat-adapter §5)
# The cheap gates run first, so a banned crate fails before anything compiles. Each step, when
# it ends, prints its label and the whole seconds it ran, as `check-all.sh` prints its checks'.
#
# The static release step decides Q-2 for the release binaries.
# Verifies: Q-2, SEC-no-system-libraries, API-icinga-via-compat-adapter
#
# Needs the toolchain of rust-toolchain.toml through rustup, cargo-deny, clang, ldd, and readelf.
#
# Usage:
#     scripts/check-build.sh [--root <dir>]
# Exit code 0 when every step passes, 1 when one fails, 2 on an unknown argument.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-build.sh [--root <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

RELEASE_TARGETS=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl)
# ring compiles C code; for aarch64 musl, clang cross-compiles it (.cargo/config.toml). The
# binutils ar archives its objects, since it reads any little-endian ELF.
export CC_aarch64_unknown_linux_musl="${CC_aarch64_unknown_linux_musl:-clang}"
# The binaries of a release, each as <package>:<binary>: the edge node and the comparison of the
# shadow operation, which an installation runs (README, Installing the node), and the hub
# (ARC-roles-by-composition §5). Keep imedge first: the self-test's case of a dynamic comparison
# binary expects imedge built and checked before it.
RELEASE_BINARIES=(imedge-node:imedge imedge-hub:imedge-hub
  imedge-adapter-php-hub:imedge-shadow-compare)

# The composition crate of each role (ARC-roles-by-composition §5), and the adapters only that
# role wires: the collectors, the state store, and the peer link to the PHP hub of an edge node
# (§1). No adapter is the hub's alone yet; each joins this list with the ticket that makes it.
EDGE_CRATE=imedge-node
HUB_CRATE=imedge-hub
EDGE_ONLY_ADAPTERS=(imedge-adapter-icmp imedge-adapter-snmp imedge-adapter-tcp
  imedge-adapter-store imedge-adapter-php-hub)
HUB_ONLY_ADAPTERS=()

# step <label> <command...> — run one step; stop the script when it fails. When the step ends,
# passed or failed, a line names it in quotes and the whole seconds it ran, before the key
# [build/step:seconds], so that a run shows which step costs what.
step() {
  local label="$1" start=$SECONDS rc=0
  shift
  echo "==> $label"
  "$@" || rc=$?
  echo "check-build: \"$label\" took $((SECONDS - start)) s [build/step:seconds]"
  if ((rc != 0)); then
    echo "check-build: $label failed" >&2
    exit 1
  fi
}

# only_ring_compiles_c — fails when a crate other than ring depends on cc, the crate that compiles
# C code in a build script (SEC-no-system-libraries §2). No crate on cc at all passes. The ADR
# allows libsqlite3-sys with its bundled SQLite as well; the gate refuses it until the hub needs
# SQLite (docs/plan/hub/02-hub-store-in-sqlite.md).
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
  others="$(tail -n +2 <<< "$out" | awk '{print $1}' | sort -u | grep -vx 'ring')"
  if [[ -n "$others" ]]; then
    echo "check-build: crates other than ring depend on cc and compile C code" \
      "(SEC-no-system-libraries §2):" >&2
    while IFS= read -r crate; do echo "  $crate"; done <<< "$others" >&2
    return 1
  fi
  echo "only ring compiles C code"
}

# roles_apart — fails when a composition crate depends, directly or through another crate, on the
# composition crate of the other role or on an adapter only the other role wires
# (ARC-roles-by-composition §5). It reads the normal and build dependencies with every feature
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
role_tests() {
  echo "--- role edge"
  cargo test -p "$EDGE_CRATE" --locked || return 1
  echo "--- role edge without the feature php-hub"
  cargo clippy -p imedge-node --locked --all-targets --no-default-features -- -D warnings \
    || return 1
  cargo test -p imedge-node --locked --no-default-features || return 1
  echo "--- feature bench"
  cargo clippy -p imedge-node --locked --all-targets --features bench -- -D warnings || return 1
  cargo test -p imedge-node --locked --features bench || return 1
  echo "--- role hub"
  cargo test -p "$HUB_CRATE" --locked || return 1
}

# static_release — each release binary an installation runs, for each musl target, links no shared
# library (SEC-no-system-libraries §1), and holds no name of node.wait. ldd reads the x86_64
# binaries; readelf reads all, since ldd cannot run a binary of another architecture.
static_release() {
  local target entry bin dynamic
  for target in "${RELEASE_TARGETS[@]}"; do
    for entry in "${RELEASE_BINARIES[@]}"; do
      cargo build --release --locked --target "$target" -p "${entry%%:*}" --bin "${entry#*:}" \
        || return 1
      bin="${CARGO_TARGET_DIR:-target}/$target/release/${entry#*:}"
      static_binary "$bin" || return 1
    done
  done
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

step "Formatting" cargo fmt --all --check
step "Dependency gates (cargo deny)" cargo deny check
step "Only ring compiles C code" only_ring_compiles_c
step "Composition crates apart" roles_apart
step "Lints (clippy)" lints
step "Build" cargo build --workspace --locked
step "Tests" cargo test --workspace --locked
step "Tests of each role" role_tests
step "Static release binaries" static_release
echo "Build, tests, lints, and dependency gates passed."
