#!/usr/bin/env bash
#
# Self-test of scripts/check-host-values.sh.
#
# Each case of scripts/fixtures/check-host-values.txt, which says its format, builds a throwaway
# git repository with a copy of the table, writes the files of its tree, runs the check against it,
# and asserts the exit code and, for a failing case, the line that names the finding: each pattern
# of the table in a searched path, a path outside the scope and an untracked file, an allow-listed
# text and one beside it, the values of the running host, and fictional MAC addresses of the
# interfaces the check reads. A value of the host enters a fixture under the temporary directory
# at run time only; a case whose value the machine does not show is skipped and named. No case's
# output may hold the kernel release or a MAC address of the host the case puts in: a finding
# names the kind of value, not the value.
#
# Verifies: NUC-checks-are-bash
# Inputs: scripts/check-host-values.sh scripts/lib/ scripts/fixtures/check-host-values.txt
#
# Usage:
#     scripts/test-check-host-values.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
CHECK="$ROOT/scripts/check-host-values.sh"
TABLE="$ROOT/scripts/fixtures/check-host-values.txt"

# The values of the running host the cases name, read as the check reads them. A MAC address of
# its own is one the check searches: neither zero, nor broadcast, nor multicast.
declare -A host=(
  [kernel]="$(uname -r)"
  [hostname]="$(uname -n)"
  [cpu]="$(grep -m1 '^model name' /proc/cpuinfo 2> /dev/null | sed 's/^[^:]*:[[:space:]]*//; s/[[:space:]]*$//')"
  [mac]=""
)
for file in /sys/class/net/*/address; do
  [[ -r "$file" ]] || continue
  mac="$(tr 'A-F' 'a-f' < "$file")"
  [[ "$mac" =~ ^[0-9a-f]{2}(:[0-9a-f]{2}){5}$ && "$mac" != 00:00:00:00:00:00 ]] || continue
  ((16#${mac:0:2} % 2 == 0)) || continue
  host[mac]="$mac"
  break
done

# searched_name <name> — whether the check searches a host name: six characters or more, and its
# first label, in lower case and without the digits and hyphens it ends in, no 'generic' line of
# the table.
searched_name() {
  local label="${1%%.*}"
  label="${label,,}" label="${label%"${label##*[!0-9-]}"}"
  ((${#1} >= 6)) && ! grep -qxF "generic | $label" "$TABLE"
}
searched_name "${host[hostname]}" || host[hostname]=""

# lacks <output> <value> — whether the output does not hold the value, in any case.
# shellcheck disable=SC2317 # run by check
lacks() { local out="${1,,}"; [[ "$out" != *"${2,,}"* ]]; }

mapfile -t lines < "$TABLE"
skipped=()
n=0
for line in "${lines[@]}"; do
  [[ "$line" == pass' | '* || "$line" == fail' | '* ]] || continue
  IFS=$'\x1f' read -r want field name tree <<< "${line// | /$'\x1f'}"
  tree="${tree//$'\x1f'/ | }"
  n=$((n + 1))
  dir="$work/case-$n"
  mkdir -p "$dir/scripts/fixtures" "$dir/net"
  cp "$TABLE" "$dir/scripts/fixtures/"
  git -C "$dir" init -q
  fixture "$dir"
  : > "$dir/README.md"
  net="$dir/net" home=/root missing="" put=() path="$PATH"
  while IFS= read -r step; do
    word="${step%% *}" rest="${step#* }"
    for k in "${!host[@]}"; do
      [[ "$rest" == *"{$k}"* ]] || continue
      if ((${#host[$k]} < 4)); then missing="$k"; break; fi
      rest="${rest//"{$k}"/${host[$k]}}"
      [[ "$k" == kernel || "$k" == mac ]] && put+=("${host[$k]}")
      [[ "$k" == mac ]] && net=/sys/class/net
    done
    case "$word" in
      allow) echo "allow | $rest | a case of the self-test" >> "$dir/scripts/fixtures/check-host-values.txt" ;;
      table) echo "$rest" >> "$dir/scripts/fixtures/check-host-values.txt" ;;
      finding)
        read -r key file text <<< "$rest"
        echo "finding | $key | $file | $(printf '%s' "$text" | sha256sum | cut -c1-64) | a case of the self-test" \
          >> "$dir/scripts/fixtures/check-host-values.txt" ;;
      net) mkdir -p "$dir/net/${rest%% *}" && echo "${rest#* }" > "$dir/net/${rest%% *}/address" ;;
      home) home="$rest" ;;
      hostname)
        mkdir -p "$dir/bin"
        # shellcheck disable=SC2016 # the fake's own expansions
        printf '#!/usr/bin/env bash\nif [[ "$1" == -n ]]; then echo %q; else exec %q "$@"; fi\n' \
          "$rest" "$(command -v uname)" > "$dir/bin/uname"
        chmod +x "$dir/bin/uname"
        path="$dir/bin:$PATH" ;;
      untracked) mkdir -p "$dir/$(dirname "${rest%% *}")" && echo "${rest#* }" >> "$dir/${rest%% *}" ;;
      *)
        mkdir -p "$dir/$(dirname "$word")"
        echo "$rest" >> "$dir/$word"
        git -C "$dir" add -- "$word" ;;
    esac
  done <<< "${tree//; /$'\n'}"
  git -C "$dir" add -- README.md
  if [[ -n "$missing" ]]; then
    skipped+=("'$name': this machine shows no $missing to search")
    continue
  fi
  out="$(PATH="$path" HOST_VALUES_NET="$net" HOME="$home" bash "$CHECK" --root "$dir" 2>&1)"; rc=$?
  table_case "$name" "$want" "$field" "$rc" "$out"
  for v in "${put[@]}"; do
    check "'$name' prints no value of the host" lacks "$out" "$v"
  done
done

for s in "${skipped[@]}"; do echo "skipped $s"; done
summary "Host values self-test"
