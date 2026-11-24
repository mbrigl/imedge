#!/usr/bin/env bash
#
# Self-test of scripts/check-build.sh.
#
# Each case copies the repository's workspace into a throwaway directory, adds one crate to the
# domain crate on purpose, and runs the build script against the copy. A crate named openssl-sys,
# as the crate that links the system OpenSSL is named, fails at cargo deny; a crate that depends
# on cc, the crate that compiles C code, fails at the gate that only ring compiles C. The added
# crates are local path crates, so the cases run without the network and stop before anything
# compiles; only cargo deny reads its advisory database over the network. Two cases put a cargo
# of their own first on the PATH: its cargo tree writes a notice on stderr, which is no crate,
# and fails when asked to, which fails the gate. The workspace as it stands passes in the run of
# check-build.sh itself.
#
# Verifies: SEC-no-system-libraries, OPS-rust-stable-cargo, Q-2
# Inputs: scripts/check-build.sh deny.toml Cargo.toml Cargo.lock rust-toolchain.toml crates/
#
# Usage:
#     scripts/test-check-build.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-build.sh"

# workspace <name> — a copy of the files of the workspace that git tracks or would track, printed
# as its path.
workspace() {
  local dir="$work/$1"
  mkdir -p "$dir"
  (cd "$ROOT" && git ls-files -z -co --exclude-standard -- Cargo.toml Cargo.lock \
    rust-toolchain.toml deny.toml .cargo crates scripts) \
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

# depend <dir> <name> — the domain crate depends on the fixture crate, and the lock file follows.
# The crates of the lock file are fetched first, a no-op once they are in the cache of cargo, so
# the update needs no network.
depend() {
  (cd "$1" && cargo fetch --locked --quiet)
  local manifest="$1/crates/imedge-domain/Cargo.toml"
  sed "s|^\[dependencies\]|[dependencies]\n$2 = { path = \"../../fixture/$2\" }|" \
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
expect "a crate other than ring that compiles C fails" "$dir" "sneaky" \
  "Only ring compiles C code failed"

# A cargo that writes a notice on stderr for cargo tree, as a wait for the lock of the package
# cache does, fails cargo tree on FAKE_TREE_ERROR, and stops at clippy, the step after the gate.
real_cargo="$(command -v cargo)"
mkdir -p "$work/bin"
cat > "$work/bin/cargo" << FAKE
#!/usr/bin/env bash
case "\$1" in
  tree)
    echo "    Blocking waiting for file lock on package cache" >&2
    if [[ -n "\${FAKE_TREE_ERROR:-}" ]]; then echo "error: \$FAKE_TREE_ERROR" >&2; exit 101; fi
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
  "only ring compiles C code" "Lints (clippy) failed"

export FAKE_TREE_ERROR="the self-test breaks cargo tree"
expect "a failing cargo tree fails the gate" "$dir" "the self-test breaks cargo tree" \
  "Only ring compiles C code failed"
unset FAKE_TREE_ERROR
export PATH="$path"

summary "Build script self-test"
