#!/usr/bin/env bash
#
# Self-test of scripts/check-outside-consumer.sh.
#
# The script builds the protocol crates in a workspace outside the repository, offline, which
# needs the release of async-snmp in Cargo's cache and runs on a human's instruction. This
# self-test decides the script without Cargo, on fixture repositories it writes: the manifest of
# the outside workspace takes the form of the dependency and of the patch entry from the README of
# proto-snmp, with the clone's URL and the full hash of HEAD; a README without the patch entry,
# and a directory without a commit, fail before any build; an argument the script does not read is
# refused. A stub cargo on the PATH answers as the case says and decides each verdict of a run:
# the expected failures without the patch pass, and a pass without the patch, another failure, a
# lock without the release of async-snmp, and a run with the patch that lacks the padding test
# fail.
#
# Inputs: scripts/check-outside-consumer.sh scripts/lib/root.sh scripts/lib/bash.sh
#
# Usage:
#     scripts/test-check-outside-consumer.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
SCRIPT="$ROOT/scripts/check-outside-consumer.sh"

# shellcheck disable=SC2317,SC2329 # run by the cases
g() { git -C "$dir" -c user.name=t -c user.email=t@t -c commit.gpgsign=false "$@"; }

# repo <name> <patch: 0|1> — a fixture repository with one commit and the README of proto-snmp,
# its section with the dependency and, with 1, the patch entry; sets dir.
# shellcheck disable=SC2317,SC2329 # run by the cases
repo() {
  dir="$work/$1"
  mkdir -p "$dir/crates/proto-snmp"
  {
    printf '# proto-snmp\n\n## Using it from another workspace\n\n```toml\n[dependencies]\n'
    printf 'proto-snmp = { git = "https://example.org/node", rev = "<commit>" }\n'
    if (($2)); then
      printf '\n[patch.crates-io]\n'
      printf 'async-snmp = { git = "https://example.org/node", rev = "<commit>" }\n'
    fi
    printf '```\n\n## Licence\n\nMIT.\n'
  } > "$dir/crates/proto-snmp/README.md"
  printf '[toolchain]\nchannel = "stable"\n' > "$dir/rust-toolchain.toml"
  git init -q "$dir"
  fixture "$dir"
  g add -A && g commit -q -m fixture
}

# shellcheck disable=SC2317,SC2329 # run by check
manifest_takes_the_readme_entry() {
  local out head line
  repo entry 1
  head="$(g rev-parse HEAD)"
  out="$("$SCRIPT" --root "$dir" --print-manifest 2>&1)" || { echo "$out" >&2; return 1; }
  for line in \
    "proto-tcp = { git = \"file://$dir\", rev = \"$head\" }" \
    "proto-icmp = { git = \"file://$dir\", rev = \"$head\" }" \
    "proto-snmp = { git = \"file://$dir\", rev = \"$head\" }" \
    "async-snmp = { git = \"file://$dir\", rev = \"$head\" }"; do
    grep -qxF -- "$line" <<< "$out" \
      || { echo "the manifest lacks: $line" >&2; echo "$out" >&2; return 1; }
  done
  # The patch entry stands under [patch.crates-io], after the dependencies.
  grep -q '^async-snmp = ' <<< "$(grep -A1 -xF '[patch.crates-io]' <<< "$out")" \
    || { echo "no patch entry under [patch.crates-io]:" >&2; echo "$out" >&2; return 1; }
  ! grep -q 'example.org\|<commit>' <<< "$out" \
    || { echo "the manifest keeps the README's URL or placeholder:" >&2; echo "$out" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
fails_without_the_readme_entry() {
  local out rc
  repo no-entry 0
  out="$(PATH="/usr/bin:/bin" "$SCRIPT" --root "$dir" 2>&1)"; rc=$?
  ((rc == 1)) || { echo "exited $rc, not 1: $out" >&2; return 1; }
  grep -q 'crates/proto-snmp/README.md states no' <<< "$out" || { echo "$out" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
fails_without_a_commit() {
  local out rc
  dir="$work/empty"
  mkdir -p "$dir"
  out="$("$SCRIPT" --root "$dir" --print-manifest 2>&1)"; rc=$?
  ((rc == 1)) || { echo "exited $rc, not 1: $out" >&2; return 1; }
  grep -q 'no git repository' <<< "$out" || { echo "$out" >&2; return 1; }
}

# shellcheck disable=SC2317,SC2329 # run by check
refuses() {
  local rc
  "$SCRIPT" "$@" > /dev/null 2>&1; rc=$?
  ((rc == 2)) || { echo "check-outside-consumer.sh $* exited $rc, not 2" >&2; return 1; }
}

# The stub cargo: 'fetch' fails, 'build' passes, and 'test' answers by STUB, with the patch entry
# in the manifest as a pass with the padding test, without it with a lock of the release.
mkdir -p "$work/bin"
cat > "$work/bin/cargo" <<'STUB'
#!/usr/bin/env bash
t=des_and_3des_answers_with_a_whole_padding_block_are_read
case "$1" in fetch) exit 101 ;; build) exit 0 ;; esac
if grep -q '^\[patch.crates-io\]' Cargo.toml; then
  [[ "$STUB" == no-padding ]] && t=other
  echo "test $t ... ok"; exit 0
fi
src='registry+https://github.com/rust-lang/crates.io-index'
[[ "$STUB" == no-release ]] && src='git+file:///elsewhere'
printf 'name = "async-snmp"\nversion = "0.18.1"\nsource = "%s"\n' "$src" > Cargo.lock
case "$STUB" in
  passes) echo "test $t ... ok"; exit 0 ;;
  other) echo "error: something else"; exit 101 ;;
  padding) echo "test $t ... FAILED"; exit 101 ;;
  *) echo 'no method named `socket` found for struct `NotificationReceiverBuilder`'; exit 101 ;;
esac
STUB
chmod +x "$work/bin/cargo"

# verdict <stub> <exit> — the script on a fixture with the patch entry, the stub cargo answering
# as <stub>, exits <exit>.
# shellcheck disable=SC2317,SC2329 # run by check
verdict() {
  local out rc
  repo "stub-$1" 1
  out="$(STUB="$1" PATH="$work/bin:$PATH" "$SCRIPT" --root "$dir" 2>&1)"; rc=$?
  ((rc == $2)) || { echo "with the stub '$1', exited $rc, not $2: $out" >&2; return 1; }
}

check "the manifest takes the README's dependency and patch entry, at the clone and HEAD" \
  manifest_takes_the_readme_entry
check "a README without the patch entry fails before any build" fails_without_the_readme_entry
check "a directory without a commit fails" fails_without_a_commit
check "an unknown argument is refused" refuses --verbose
check "a second positional argument is refused" refuses --print-manifest extra
check "a build without the patch that fails on NotificationReceiverBuilder::socket passes" \
  verdict unbuilt 0
check "a padding test that fails without the patch passes" verdict padding 0
check "a run without the patch that passes fails" verdict passes 1
check "a run without the patch that fails for another reason fails" verdict other 1
check "a lock without the release of async-snmp fails" verdict no-release 1
check "a run with the patch without the padding test fails" verdict no-padding 1
summary "Outside consumer self-test"
