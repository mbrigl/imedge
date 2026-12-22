#!/usr/bin/env bash
#
# Shows G-13 for the protocol crates: a workspace outside this repository builds proto-tcp,
# proto-icmp, and proto-snmp by a git dependency on this repository at the commit HEAD, with the
# patch entry of async-snmp that crates/proto-snmp/README.md states, and runs the tests of
# proto-icmp and proto-snmp there. The test of the padding,
# des_and_3des_answers_with_a_whole_padding_block_are_read, must pass among them
# (OPS-consumers-name-async-snmp-patch §2). The same workspace without the patch entry must then
# fail, and the script says how:
#
#   - proto-snmp does not build: the release of async-snmp lacks
#     NotificationReceiverBuilder::socket, which the trap receiver calls; or
#   - the test of the padding fails.
#
# Either failure is the expected one; a pass, or a failure of another kind, fails the script.
# Cargo tests no crate outside its own workspace that has a dev-dependency, so the workspace only
# builds proto-tcp, whose tests use socket2.
#
# It writes the dependency lines and the patch entry from the form of the README's section "Using
# it from another workspace", with the URL file://<root> and the full hash of HEAD, so a README
# whose entry is wrong fails here. It builds HEAD, not the working tree: commit a change first.
#
# It needs no network. The registry's crates come from the local cache of Cargo, by --offline: the
# variant without the patch needs the release async-snmp 0.18.1 there, which the build of this
# workspace never downloads. Cargo refuses to fetch a git dependency in offline mode, even from a
# file:// URL, unless its cache holds the commit already. So one 'cargo fetch' first copies the
# commit from the clone into Cargo's git cache, with crates.io replaced by an empty directory, and
# stops at the first crate of crates.io, as it must; the git cache of CARGO_HOME keeps the commit,
# as it does for any git dependency. The workspace, its lock file, and its target directory live
# in a temporary directory, which the script removes on exit.
#
# A run builds the crates and their dependencies twice in a target directory of its own, about
# 20 seconds in the Dev Container. It needs the release of async-snmp in the local cache, which
# neither this workspace's build nor a clean CI job downloads, and offline nothing fetches it. So
# it runs on a human's instruction, not in scripts/check-all.sh (NUC-checks-are-bash §7); its
# self-test, scripts/test-check-outside-consumer.sh, runs there.
#
# Verifies: G-13, OPS-consumers-name-async-snmp-patch
#
# Usage:
#     scripts/check-outside-consumer.sh [--root <dir>] [--print-manifest]
# --print-manifest  print the manifest of the outside workspace, patch entry included, and stop
# Exit code 0 when the workspace builds and passes with the patch and fails as expected without
# it, 1 otherwise, and 2 on an argument it does not read or a root that is no directory.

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

# The two lines of the README's section that a consumer copies: the dependency on proto-snmp and
# the patch entry of async-snmp under [patch.crates-io], each a git URL and '<commit>'.
section="$(sed -n '/^## Using it from another workspace/,/^## /p' "$ROOT/$readme" 2>/dev/null)"
dep_line="$(grep -m1 -E '^proto-snmp = \{ git = "[^"]+", rev = "<commit>" \}$' <<< "$section")"
patch_line="$(grep -A1 -E '^\[patch\.crates-io\]$' <<< "$section" \
  | grep -m1 -E '^async-snmp = \{ git = "[^"]+", rev = "<commit>" \}$')"
[[ -n "$dep_line" && -n "$patch_line" ]] \
  || fail "$readme states no dependency 'proto-snmp = { git = \"<url>\", rev = \"<commit>\" }'" \
    "and no patch entry 'async-snmp = { git = \"<url>\", rev = \"<commit>\" }' under" \
    "[patch.crates-io] in its section 'Using it from another workspace'"

# local_entry <line> — the README's line with the clone's URL and HEAD's hash in place of its own.
local_entry() {
  sed -E "s|git = \"[^\"]+\"|git = \"file://$ROOT\"|; s|<commit>|$rev|" <<< "$1"
}

# manifest <with patch: 0|1> — the manifest of the outside workspace: a library of its own, a
# workspace of its own, the three crates, and, with 1, the patch entry.
manifest() {
  local crate
  printf '[package]\nname = "outside-consumer"\nversion = "0.0.0"\nedition = "2024"\n'
  printf 'publish = false\n\n[workspace]\n\n[dependencies]\n'
  for crate in proto-tcp proto-icmp proto-snmp; do
    local_entry "${dep_line/#proto-snmp/$crate}"
  done
  if (($1)); then
    printf '\n[patch.crates-io]\n'
    local_entry "$patch_line"
  fi
}

if ((print_only)); then
  manifest 1
  exit 0
fi

command -v cargo > /dev/null || fail "cargo is not installed"

tmp="$(mktemp -d)" || fail "no temporary directory"
trap 'rm -rf "$tmp"' EXIT
ws="$tmp/workspace"
mkdir -p "$ws/src" "$tmp/empty"
: > "$ws/src/lib.rs"
# The toolchain this repository pins, which the crates' rust-version needs.
cp "$ROOT/rust-toolchain.toml" "$ws/" 2> /dev/null || true
manifest 1 > "$ws/Cargo.toml"
export CARGO_TARGET_DIR="$tmp/target"
unset CARGO_BUILD_TARGET

echo "$name: the outside workspace builds the protocol crates of ${rev:0:12} from file://$ROOT"
dirty="$(git -C "$ROOT" status --porcelain -- crates/proto-tcp crates/proto-icmp crates/proto-snmp \
  vendor 2> /dev/null)"
if [[ -n "$dirty" ]]; then
  echo "$name: the working tree changes a protocol crate or vendor/;" \
    "the run builds HEAD without them"
fi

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

# With the patch: the three crates build, and the tests of proto-icmp and proto-snmp pass.
if ! run "$tmp/build.log" build; then
  # A commit missing from the git cache shows in the fetch, not in the offline build.
  grep -i 'error' -A4 "$tmp/fetch.log" >&2
  tail -n 40 "$tmp/build.log" >&2
  fail "with the patch entry, the outside workspace does not build"
fi
if ! run "$tmp/test.log" test --no-fail-fast -p proto-icmp -p proto-snmp; then
  grep -E '^test .* FAILED$|^error' "$tmp/test.log" >&2
  tail -n 40 "$tmp/test.log" >&2
  fail "with the patch entry, the tests of proto-icmp and proto-snmp fail in the outside workspace"
fi
grep -q "^test $padding_test \.\.\. ok$" "$tmp/test.log" \
  || fail "with the patch entry, the test $padding_test did not run in the outside workspace"
passed="$(grep -c '^test .* \.\.\. ok$' "$tmp/test.log")"
echo "$name: with the patch entry, it builds proto-tcp, proto-icmp, and proto-snmp," \
  "and $passed tests pass, $padding_test among them"

# Without the patch: the release of async-snmp from the cache, and proto-snmp must fail.
manifest 0 > "$ws/Cargo.toml"
rm -f "$ws/Cargo.lock"
if run "$tmp/unpatched.log" test --no-fail-fast -p proto-snmp; then
  fail "without the patch entry, proto-snmp builds and $padding_test passes:" \
    "the test does not see the patch"
fi
locked="$(grep -A2 '^name = "async-snmp"$' "$ws/Cargo.lock" 2> /dev/null)"
if ! grep -q '^source = "registry+' <<< "$locked"; then
  tail -n 20 "$tmp/unpatched.log" >&2
  fail "without the patch entry, cargo found no release of async-snmp offline:" \
    "the variant decides nothing"
fi
unbuilt="no method named \`socket\` found for struct \`NotificationReceiverBuilder\`"
if grep -q "$unbuilt" "$tmp/unpatched.log"; then
  echo "$name: without the patch entry, proto-snmp does not build on the release of async-snmp," \
    "which lacks NotificationReceiverBuilder::socket — as expected"
elif grep -q "^test $padding_test \.\.\. FAILED$" "$tmp/unpatched.log"; then
  echo "$name: without the patch entry, $padding_test fails — as expected"
else
  tail -n 40 "$tmp/unpatched.log" >&2
  fail "without the patch entry, proto-snmp fails for another reason than the patch"
fi
echo "$name: G-13 holds at ${rev:0:12}."
