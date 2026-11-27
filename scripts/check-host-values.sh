#!/usr/bin/env bash
#
# Check that the tracked test data holds no value of the host it was made on.
#
# The captures of the Dev Container's snmpd once held a MAC address with three real octets, the
# paths of the Dev Container's home and workspace, of the agent's configuration and of the VS Code
# server, and the kernel and processor of the host (AGENTS.md §5: a mistake a check would have
# caught becomes one). The table scripts/fixtures/check-host-values.txt names the tracked paths
# this check searches, the texts it refuses there, and the texts it lets stand with their reasons.
# Besides the table's texts, it refuses these values of the machine it runs on:
#
#   hostname  its host name, as uname -n says, as a word of its own; not a name shorter than six
#             characters, nor one whose first label, without the digits and hyphens it ends in,
#             the table names on a 'generic' line, such as localhost or runner
#   kernel    its kernel release, as uname -r says
#   cpu       the model of its first processor, as /proc/cpuinfo names it
#   home      the home of the user who runs it, $HOME, where it stands below /home or /Users
#   mac       each MAC address of its network interfaces, but the zero, broadcast, and multicast
#             addresses, in any case: in full, its octets in hex separated by ':', '-', or a space
#             as net-snmp's Hex-STRING writes them, each maybe without its leading zero, or not
#             separated at all, in Cisco's dotted form or three groups of a hex dump, and as six
#             decimal arcs of an OID index; the IPv6 interface id EUI-64 derives from it, as text in
#             any compression and as the arcs of an OID index; of a locally administered address,
#             whose octets are random, also its first three and its last three octets in a token
#             shaped as a MAC address, but not of Docker's 02:42, nor a half with two zero octets
#
# A value shorter than four characters is not searched, and the check says so on a line of its
# own. A finding names the file, the line, and the pattern, and ends in [host/pattern:<reason>],
# or names the kind of value and ends in [host/value:<kind>]; it never prints a value of the host,
# so that its output may stand in a log. A 'finding' line of the table lets one finding of a
# pattern stand by its key, its file, and the SHA-256 of its line. The check refuses one for a
# value of the host: the pointer alone would say that the line holds a value of the author's host,
# so a false finding of a value is cleared by changing the fictional data instead.
#
# The interfaces are read from /sys/class/net/<iface>/address, or from the directory
# HOST_VALUES_NET names, laid out the same way; scripts/test-check-host-values.sh passes fixtures.
#
# A trace of this script, bash -x, prints the values of the host it searches for: never share
# one, nor paste it into a tracked file, an issue, or a log.
#
# Pure bash + coreutils/grep/git; git grep searches the tracked files and separates the file and
# the line number of a match by NUL, which every git writes alike. Usage:
#     scripts/check-host-values.sh [--root <dir>]
# The root defaults to this repository. Exit code 0 when the check passes, 1 otherwise, and 2 on
# an argument it does not read or a root that is no directory.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/check.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/check.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/check-host-values.sh [--root <dir>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

TABLE="scripts/fixtures/check-host-values.txt"
NET="${HOST_VALUES_NET:-/sys/class/net}"

if [[ ! -f "$ROOT/$TABLE" ]]; then
  echo "Host values check FAILED:" >&2
  echo "  - $TABLE: not found — nothing says where to search [host/table:absent]" >&2
  exit 1
fi

# ---------------------------------------------------------------------------------------------
# The table.

scopes=() allows=() generic=()
# The findings the table lets stand: "<key> <file> <sha256 of the line>".
declare -A excused=()
# Each search: the key it ends in, what a finding says, the grep options, and the expression.
keys=() whats=() opts=() exprs=()

# search <key> <what> <grep options> <expression> — one search over the files.
search() { keys+=("$1") whats+=("$2") opts+=("$3") exprs+=("$4"); }

n=0
while IFS= read -r line; do
  n=$((n + 1))
  [[ -n "$line" && "$line" != '#'* ]] || continue
  IFS=$'\x1f' read -r -a f <<< "${line// | /$'\x1f'}"
  case "${f[0]}:${#f[@]}" in
    scope:2) scopes+=(":(glob)${f[1]}") ;;
    pattern:4)
      if [[ "${f[2]}" =~ ^[a-z]+$ && -n "${f[1]}" && -n "${f[3]}" ]]; then
        search "host/pattern:${f[2]}" "'${f[1]}', ${f[3]}" "-F" "${f[1]}"
        continue
      fi
      add_error "$TABLE:$n: '$line' names no text, one lower-case word for its reason, and what it is [host/table:form]" ;;
    allow:3)
      if [[ -n "${f[1]}" && -n "${f[2]}" ]]; then allows+=("${f[1]}"); continue; fi
      add_error "$TABLE:$n: '$line' names no text and its reason [host/table:form]" ;;
    generic:2) generic+=("${f[1]}") ;;
    finding:5)
      if [[ "${f[1]}" == host/value:* ]]; then
        add_error "$TABLE:$n: lets a finding of a value of the host stand, which says that the line holds a value of the author's host; change the fictional data instead [host/table:value]"
        continue
      fi
      if [[ "${f[1]}" =~ ^host/pattern:[a-z]+$ && -n "${f[2]}" && "${f[3]}" =~ ^[0-9a-f]{64}$ && -n "${f[4]}" ]]; then
        excused["${f[1]} ${f[2]} ${f[3]}"]=1
        continue
      fi
      add_error "$TABLE:$n: '$line' names no key, file, SHA-256 of the line, and its reason [host/table:form]" ;;
    pass:*|fail:*) ;;
    *) add_error "$TABLE:$n: '$line' is no line 'scope', 'pattern', 'allow', 'finding', or 'generic' of the table, nor a case [host/table:form]" ;;
  esac
done < "$ROOT/$TABLE"
((${#scopes[@]})) || add_error "$TABLE: names no 'scope' to search [host/table:scope]"

# ---------------------------------------------------------------------------------------------
# The values of this host.

skipped=()

# value <kind> <value> <grep options> [<expression>] — search a value of the host, unless it is
# shorter than four characters.
value() {
  if ((${#2} < 4)); then
    skipped+=("$1")
    return
  fi
  search "host/value:$1" "the $1 of this host" "$3" "${4:-$2}"
}

# A host name says little when it is short or one many hosts carry: the first label of the name,
# without the digits and hyphens it ends in, stands as a 'generic' line of the table.
name="$(uname -n)"
label="${name%%.*}" label="${label,,}"
label="${label%"${label##*[!0-9-]}"}"
if ((${#name} < 6)) || _contains "$label" "${generic[@]}"; then
  skipped+=(hostname)
else
  value hostname "$name" "-F -w"
fi
value kernel "$(uname -r)" "-F"
cpu="$(grep -m1 '^model name' /proc/cpuinfo 2> /dev/null | sed 's/^[^:]*:[[:space:]]*//; s/[[:space:]]*$//')"
value cpu "$cpu" "-F"
if [[ "${HOME:-}" =~ ^/(home|Users)/[^/]+ ]]; then
  value home "${BASH_REMATCH[0]}" "-F"
fi

# octet <hh> — an ERE of an octet written in hex, which may drop its leading zero.
octet() { if [[ "$1" == 0? ]]; then echo "0?${1:1}"; else echo "$1"; fi; }

# hextet <hhhh> — an ERE of a group of IPv6 text: its digits without the leading zeros, after up to
# as many zeros as it dropped.
hextet() {
  local h="${1#"${1%%[!0]*}"}"
  if [[ -z "$h" ]]; then echo '0{1,4}'; else echo "0{0,$((4 - ${#h}))}$h"; fi
}

# arcs <hh>... — the octets as decimal arcs of an OID, an ERE with no digit beside it.
arcs() {
  local out="" o
  for o in "$@"; do out+="${out:+\\.}$((16#$o))"; done
  echo "(^|[^0-9])$out([^0-9]|$)"
}

# mac <what> <ERE> — one search of a form of a MAC address, in any case.
mac() { search host/value:mac "$1 of this host" "-E -i" "$2"; }

B='(^|[^0-9a-f])' E='([^0-9a-f]|$)' S='[: -]' X='[0-9a-f]{1,2}'
declare -A seen_mac=()
macs=0
for file in "$NET"/*/address; do
  [[ -r "$file" ]] || continue
  mac="$(tr 'A-F' 'a-f' < "$file")"
  [[ "$mac" =~ ^([0-9a-f]{2}):([0-9a-f]{2}):([0-9a-f]{2}):([0-9a-f]{2}):([0-9a-f]{2}):([0-9a-f]{2})$ ]] || continue
  o=("${BASH_REMATCH[@]:1}")
  # The zero address, and broadcast and multicast, whose first octet is odd, identify nothing.
  [[ "$mac" != 00:00:00:00:00:00 ]] || continue
  ((16#${o[0]} % 2 == 0)) || continue
  [[ -z "${seen_mac[$mac]:-}" ]] || continue
  seen_mac[$mac]=1 macs=$((macs + 1))
  r=()
  for h in "${o[@]}"; do r+=("$(octet "$h")"); done
  # In full: its octets separated by ':', '-', or a space, as net-snmp's Hex-STRING writes them,
  # each maybe without its leading zero; in hex without separators; in three groups of four, as
  # Cisco's dotted form and a hex dump write them; and as six arcs of an OID index.
  mac "a MAC address" "$B${r[0]}$S${r[1]}$S${r[2]}$S${r[3]}$S${r[4]}$S${r[5]}$E"
  search host/value:mac "a MAC address of this host" "-F -i" "${o[0]}${o[1]}${o[2]}${o[3]}${o[4]}${o[5]}"
  mac "a MAC address in groups" "$B${o[0]}${o[1]}[. ]${o[2]}${o[3]}[. ]${o[4]}${o[5]}$E"
  search host/value:mac "a MAC address of this host as the arcs of an OID" "-E" "$(arcs "${o[@]}")"
  # The interface id of IPv6 that EUI-64 derives from it: the universal/local bit flipped, and ff fe
  # between its halves; as the groups of IPv6 text, in any compression, and as the last eight arcs
  # of an address in an OID index. Its second and third group are never zero; the first and the
  # last may be, and compressed into '::'.
  u="$(printf '%02x' $((16#${o[0]} ^ 2)))"
  g=("$u${o[1]}" "${o[2]}ff" "fe${o[3]}" "${o[4]}${o[5]}")
  if [[ "${g[0]}" == 0000 ]]; then first=":(0{1,4})?:"; else first=":$(hextet "${g[0]}"):"; fi
  if [[ "${g[3]}" == 0000 ]]; then last="(:0{1,4}|::)?"; else last=":$(hextet "${g[3]}")"; fi
  mac "the IPv6 interface id of a MAC address" \
    "$first$(hextet "${g[1]}"):$(hextet "${g[2]}")$last([^0-9a-f:]|$)"
  search host/value:mac "the IPv6 interface id of a MAC address of this host as the arcs of an OID" \
    "-E" "$(arcs "$u" "${o[1]}" "${o[2]}" ff fe "${o[3]}" "${o[4]}" "${o[5]}")"
  # A locally administered address is random, so either half of it identifies the host, in a token
  # shaped as a MAC address: six octets with separators, or twelve hex digits. Docker's 02:42 is
  # not random, and the rest of its address is the container's IPv4 address, alike on every
  # Docker host; a half with two zero octets has too little of its own.
  ((16#${o[0]} & 2)) || continue
  [[ "${o[0]}${o[1]}" != 0242 ]] || continue
  for half in 0 3; do
    h=("${o[@]:half:3}") z=0
    for x in "${h[@]}"; do [[ "$x" != 00 ]] || z=$((z + 1)); done
    ((z < 2)) || continue
    hr=("${r[@]:half:3}")
    if ((half == 0)); then
      mac "three octets of a locally administered MAC address" "$B${hr[0]}$S${hr[1]}$S${hr[2]}$S$X$S$X$S$X$E"
      mac "three octets of a locally administered MAC address" "$B${h[0]}${h[1]}${h[2]}[0-9a-f]{6}$E"
    else
      mac "three octets of a locally administered MAC address" "$B$X$S$X$S$X$S${hr[0]}$S${hr[1]}$S${hr[2]}$E"
      mac "three octets of a locally administered MAC address" "${B}[0-9a-f]{6}${h[0]}${h[1]}${h[2]}$E"
    fi
  done
done
((macs)) || skipped+=("MAC addresses")

# ---------------------------------------------------------------------------------------------
# The search.

files=()
if ((${#scopes[@]})); then
  mapfile -d '' -t files < <(git -C "$ROOT" ls-files -z -- "${scopes[@]}")
fi

# sha256 <text> — the SHA-256 of the text, in hex, as a 'finding' line of the table names it.
sha256() {
  if command -v sha256sum > /dev/null; then
    printf '%s' "$1" | sha256sum | cut -c1-64
  else
    printf '%s' "$1" | shasum -a 256 | cut -c1-64
  fi
}

findings=()
if ((${#files[@]})); then
  # git grep -z ends the file and the line number of a match each in NUL, so that a colon in a
  # path or in a match does not blur where the line number stands.
  for i in "${!keys[@]}"; do
    # shellcheck disable=SC2086 # the options are words of their own
    while IFS= read -r -d '' file && IFS= read -r -d '' ln && IFS= read -r text; do
      line="$text"
      for a in "${allows[@]}"; do text="${text//"$a"/}"; done
      grep -a -q ${opts[i]} -e "${exprs[i]}" <<< "$text" || continue
      if ((${#excused[@]})) && [[ -n "${excused["${keys[i]} $file $(sha256 "$line")"]:-}" ]]; then
        continue
      fi
      findings+=("$file:$ln: holds ${whats[i]} [${keys[i]}]")
    done < <(git -C "$ROOT" grep --no-color --text -z -n ${opts[i]} -e "${exprs[i]}" -- "${scopes[@]}")
  done
fi
if ((${#findings[@]})); then
  mapfile -t findings < <(printf '%s\n' "${findings[@]}" | sort -u)
  errors+=("${findings[@]}")
fi

if ((${#errors[@]})); then
  echo "Host values check FAILED:" >&2
  printf '  - %s\n' "${errors[@]}" >&2
  exit 1
fi

for s in "${skipped[@]}"; do
  echo "Host values check skipped the $s of this host: none to search, too short, or generic. [host/value:skipped]"
done
echo "Host values check passed: ${#files[@]} tracked files searched for ${#keys[@]} patterns and values of this host. [host/check:passed]"
exit 0
