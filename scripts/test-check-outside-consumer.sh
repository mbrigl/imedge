#!/usr/bin/env bash
#
# Self-test of scripts/check-outside-consumer.sh.
#
# The script builds the protocol crates in a workspace outside the repository, offline from
# Cargo's cache. This self-test decides the script without Cargo, on fixture repositories it
# writes: the manifest of the outside workspace takes the form of the dependency from the README
# of proto-snmp, with the clone's URL and the full hash of HEAD, and holds no patch entry; a
# README without the dependency, a README that names a patch entry, and a directory without a
# commit fail before any build; an argument the script does not read is refused. A stub cargo on
# the PATH answers as the case says and decides each verdict of a run: a build and tests that pass
# with the padding test pass, and a failed build, failed tests, a run without the padding test,
# and a lock that names async-snmp from another source than crates.io fail.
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

# repo <name> <entry: 0|1> <patch: 0|1> — a fixture repository with one commit and the README of
# proto-snmp, its section with, by 1, the dependency and the patch entry; sets dir.
# shellcheck disable=SC2317,SC2329 # run by the cases
repo() {
  dir="$work/$1"
  mkdir -p "$dir/crates/proto-snmp"
  {
    printf '# proto-snmp\n\n## Using it from another workspace\n\n```toml\n[dependencies]\n'
    if (($2)); then
      printf 'proto-snmp = { git = "https://example.org/node", rev = "<commit>" }\n'
    fi
    if (($3)); then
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
  repo entry 1 0
  head="$(g rev-parse HEAD)"
  out="$("$SCRIPT" --root "$dir" --print-manifest 2>&1)" || { echo "$out" >&2; return 1; }
  for line in \
    "proto-tcp = { git = \"file://$dir\", rev = \"$head\" }" \
    "proto-icmp = { git = \"file://$dir\", rev = \"$head\" }" \
    "proto-snmp = { git = \"file://$dir\", rev = \"$head\" }"; do
    grep -qxF -- "$line" <<< "$out" \
      || { echo "the manifest lacks: $line" >&2; echo "$out" >&2; return 1; }
  done
  ! grep -q 'patch\|async-snmp' <<< "$out" \
    || { echo "the manifest names a patch or async-snmp:" >&2; echo "$out" >&2; return 1; }
  ! grep -q 'example.org\|<commit>' <<< "$out" \
    || { echo "the manifest keeps the README's URL or placeholder:" >&2; echo "$out" >&2; return 1; }
}

# fails_before_a_build <name> <entry: 0|1> <patch: 0|1> <needle> — the script on a fixture whose
# README has the entry and the patch as given exits 1 with the needle, without cargo on the PATH.
# shellcheck disable=SC2317,SC2329 # run by check
fails_before_a_build() {
  local out rc
  repo "$1" "$2" "$3"
  out="$(PATH="/usr/bin:/bin" "$SCRIPT" --root "$dir" 2>&1)"; rc=$?
  ((rc == 1)) || { echo "exited $rc, not 1: $out" >&2; return 1; }
  grep -qF -- "$4" <<< "$out" || { echo "$out" >&2; return 1; }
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

# The stub cargo: 'fetch' fails, as it does at its first crate of crates.io; 'build' writes a lock
# with async-snmp and passes; 'test' passes with the padding test. STUB turns one of them wrong.
mkdir -p "$work/bin"
cat > "$work/bin/cargo" <<'STUB'
#!/usr/bin/env bash
t=des_and_3des_answers_with_a_whole_padding_block_are_read
case "$1" in
  fetch) exit 101 ;;
  build)
    [[ "$STUB" == unbuilt ]] && { echo "error: could not compile"; exit 101; }
    src='registry+https://github.com/rust-lang/crates.io-index'
    [[ "$STUB" == no-release ]] && src='git+file:///elsewhere'
    printf 'name = "async-snmp"\nversion = "0.20.2"\nsource = "%s"\n' "$src" > Cargo.lock
    exit 0 ;;
esac
case "$STUB" in
  failing) echo "test $t ... FAILED"; exit 101 ;;
  no-padding) echo "test other ... ok"; exit 0 ;;
  *) echo "test $t ... ok"; exit 0 ;;
esac
STUB
chmod +x "$work/bin/cargo"

# verdict <stub> <exit> — the script on a fixture with the README's entry, the stub cargo
# answering as <stub>, exits <exit>.
# shellcheck disable=SC2317,SC2329 # run by check
verdict() {
  local out rc
  repo "stub-$1" 1 0
  out="$(STUB="$1" PATH="$work/bin:$PATH" "$SCRIPT" --root "$dir" 2>&1)"; rc=$?
  ((rc == $2)) || { echo "with the stub '$1', exited $rc, not $2: $out" >&2; return 1; }
}

check "the manifest takes the README's dependency, at the clone and HEAD, with no patch entry" \
  manifest_takes_the_readme_entry
check "a README without the dependency fails before any build" \
  fails_before_a_build no-entry 0 0 'crates/proto-snmp/README.md states no'
check "a README that names a patch entry fails before any build" \
  fails_before_a_build patched 1 1 'crates/proto-snmp/README.md names a patch entry'
check "a directory without a commit fails" fails_without_a_commit
check "an unknown argument is refused" refuses --verbose
check "a second positional argument is refused" refuses --print-manifest extra
check "a build and tests that pass with the padding test pass" verdict passes 0
check "a build that fails fails" verdict unbuilt 1
check "tests that fail fail" verdict failing 1
check "a run without the padding test fails" verdict no-padding 1
check "a lock with async-snmp from another source than crates.io fails" verdict no-release 1
summary "Outside consumer self-test"
