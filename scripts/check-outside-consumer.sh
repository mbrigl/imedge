#!/usr/bin/env bash
#
# Shows G-13 for the protocol crates: a workspace outside this repository builds proto-tcp,
# proto-icmp, and proto-snmp by a git dependency on this repository at the commit HEAD, by the
# dependency entry that crates/proto-snmp/README.md states and with no patch entry, and runs the
# tests of proto-icmp and proto-snmp there (OPS-async-snmp-released-unpatched §8, §10). The test
# of the padding, des_and_3des_answers_with_a_whole_padding_block_are_read, must pass among them
# (OPS-async-snmp-released-unpatched §9), and the workspace's lock file must name async-snmp from
# crates.io. Cargo tests no crate outside its own workspace that has a dev-dependency, so the
# workspace only builds proto-tcp, whose tests use socket2.
#
# It writes the dependency lines from the form of the README's section "Using it from another
# workspace", with the URL file://<root> in place of the README's and the full hash of HEAD, so a
# README whose entry has another form, or whose section names a patch entry, fails here. It builds
# HEAD, not the working tree: commit a change first.
#
# It needs no network. The registry's crates come from the local cache of Cargo, by --offline, which
# 'cargo fetch --locked' fills: the outside workspace needs no crate the workspace lacks. So a
# [[check]] table of nuc.toml declares it (OPS-uncached-crate-check-runs-offline §3). In a fresh
# clone, run 'cargo fetch --locked' once first, as CI does before nuc gate runs. Cargo refuses to
# fetch a git dependency in offline mode, even from a file:// URL, unless its cache holds the commit
# already. So one 'cargo fetch' first copies the commit from the clone into Cargo's git cache, with
# crates.io replaced by an empty directory, and stops at the first crate of crates.io, as it must.
# That Cargo copies the git dependency before it reads crates.io is the behaviour of cargo 1.100.0,
# which rust-toolchain.toml pins, not a documented one. The git cache of CARGO_HOME keeps the
# commit, as it does for any git dependency. The workspace, its lock file, and its target directory,
# where the crates and their dependencies build in about 20 seconds in the Dev Container, live in a
# temporary directory, which the script removes on exit.
#
# Verifies: G-13, OPS-async-snmp-released-unpatched
#
# Usage:
#     scripts/check-outside-consumer.sh [--root <dir>] [--print-manifest]
# --print-manifest  print the manifest of the outside workspace and stop
# Exit code 0 when the workspace builds and its tests pass, the padding test among them, 1
# otherwise, and 2 on an argument it does not read or a root that is no directory.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-outside-consumer.sh [--root <dir>] [--print-manifest]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
print_only=0
if [[ "${1:-}" == --print-manifest ]]; then
  print_only=1
  shift
fi
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

name="check-outside-consumer"
readme="crates/proto-snmp/README.md"
padding_test="des_and_3des_answers_with_a_whole_padding_block_are_read"

fail() { echo "$name: $*" >&2; exit 1; }

rev="$(git -C "$ROOT" rev-parse -q --verify 'HEAD^{commit}' 2>/dev/null)" \
  || fail "$ROOT is no git repository with a commit HEAD"

# The line of the README's section that a consumer copies: the dependency on proto-snmp, a git
# URL and '<commit>'. The section must name no patch entry.
section="$(sed -n '/^## Using it from another workspace/,/^## /p' "$ROOT/$readme" 2>/dev/null)"
dep_line="$(grep -m1 -E '^proto-snmp = \{ git = "[^"]+", rev = "<commit>" \}$' <<< "$section")"
[[ -n "$dep_line" ]] \
  || fail "$readme states no dependency 'proto-snmp = { git = \"<url>\", rev = \"<commit>\" }'" \
    "in its section 'Using it from another workspace'"
if grep -q -E '^\[patch' <<< "$section"; then
  fail "$readme names a patch entry in its section 'Using it from another workspace':" \
    "a consumer needs none (OPS-async-snmp-released-unpatched §8)"
fi

# local_entry <line> — the README's line with the clone's URL and HEAD's hash in place of its own.
local_entry() {
  sed -E "s|git = \"[^\"]+\"|git = \"file://$ROOT\"|; s|<commit>|$rev|" <<< "$1"
}

# manifest — the manifest of the outside workspace: a library of its own, a workspace of its own,
# and the three crates.
manifest() {
  local crate
  printf '[package]\nname = "outside-consumer"\nversion = "0.0.0"\nedition = "2024"\n'
  printf 'publish = false\n\n[workspace]\n\n[dependencies]\n'
  for crate in proto-tcp proto-icmp proto-snmp; do
    local_entry "${dep_line/#proto-snmp/$crate}"
  done
}

if ((print_only)); then
  manifest
  exit 0
fi

command -v cargo > /dev/null || fail "cargo is not installed"

tmp="$(mktemp -d)" || fail "no temporary directory"
trap 'rm -rf "$tmp"' EXIT
ws="$tmp/workspace"
mkdir -p "$ws/src" "$tmp/empty"
: > "$ws/src/lib.rs"
# The toolchain this repository pins, which the crates' rust-version needs.
cp "$ROOT/rust-toolchain.toml" "$ws/" || fail "no rust-toolchain.toml to copy from $ROOT"
manifest > "$ws/Cargo.toml"
export CARGO_TARGET_DIR="$tmp/target"
unset CARGO_BUILD_TARGET

echo "$name: the outside workspace builds the protocol crates of ${rev:0:12} from file://$ROOT"

# The commit into Cargo's git cache, with no network: the git source is the clone, and crates.io
# an empty directory, at whose first crate the fetch stops.
(cd "$ws" && cargo fetch --config 'source.crates-io.replace-with = "outside-consumer-none"' \
  --config "source.outside-consumer-none.directory = \"$tmp/empty\"") > "$tmp/fetch.log" 2>&1

# run <log> <cargo arguments...> — one offline cargo command in the workspace, its output in the
# log.
run() {
  local log="$1"
  shift
  (cd "$ws" && cargo "$@" --offline) > "$log" 2>&1
}

# The three crates build, and the tests of proto-icmp and proto-snmp pass.
if ! run "$tmp/build.log" build; then
  # A commit missing from the git cache shows in the fetch, not in the offline build.
  grep -i 'error' -A4 "$tmp/fetch.log" >&2
  tail -n 40 "$tmp/build.log" >&2
  fail "the outside workspace does not build"
fi
locked="$(grep -A2 '^name = "async-snmp"$' "$ws/Cargo.lock" 2> /dev/null)"
grep -q '^source = "registry+https://github.com/rust-lang/crates.io-index"$' <<< "$locked" \
  || fail "the outside workspace does not build async-snmp from crates.io: ${locked:-no entry}"
if ! run "$tmp/test.log" test --no-fail-fast -p proto-icmp -p proto-snmp; then
  grep -E '^test .* FAILED$|^error' "$tmp/test.log" >&2
  tail -n 40 "$tmp/test.log" >&2
  fail "the tests of proto-icmp and proto-snmp fail in the outside workspace"
fi
grep -q "^test $padding_test \.\.\. ok$" "$tmp/test.log" \
  || fail "the test $padding_test did not run in the outside workspace"
passed="$(grep -c '^test .* \.\.\. ok$' "$tmp/test.log")"
echo "$name: it builds proto-tcp, proto-icmp, and proto-snmp on async-snmp from crates.io," \
  "and $passed tests pass, $padding_test among them"
echo "$name: G-13 holds at ${rev:0:12}."
