#!/usr/bin/env bash
#
# Self-test of scripts/check-all.sh, its --changed mode and its output in particular.
#
# Each case runs a copy of this repository's check-all.sh in a throwaway git repository whose
# scripts are stubs: every script the copy runs is replaced by one that prints its own name, so
# the test sees which ran. The self-test stubs declare their inputs in an '# Inputs:' line — a
# file, a directory, a path that does not exist, or no line at all — and the cases change one
# path on a branch and assert which self-tests ran. The checks themselves run in every case.
#
# Inputs: scripts/check-all.sh scripts/lib/
#
# Usage:
#     scripts/test-check-all.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
RUNNER="$ROOT/scripts/check-all.sh"
# The copies the cases run take a lock under $work, never the one of a run of this machine.
export CHECK_ALL_LOCK="$work/lock"

# g <dir> <git args...> — git in the fixture with an identity, so that commits need no config.
g() {
  local dir="$1"; shift
  fixture "$dir"
  git -C "$dir" -c user.name=t -c user.email=t@example.invalid "$@"
}

# The scripts the runner runs, in its order, read with the pattern the rule docs/check-lists
# of check-docs.sh uses.
scripts=()
while IFS= read -r line; do
  [[ "$line" =~ ^[[:space:]]*run[[:space:]]+\"[^\"]*\"[[:space:]]+(scripts/[A-Za-z0-9._-]+\.sh) ]] \
    && scripts+=("${BASH_REMATCH[1]}")
done < "$RUNNER"
tests=()
checks=()
for s in "${scripts[@]}"; do
  if [[ "$s" == scripts/test-*.sh ]]; then tests+=("$s"); else checks+=("$s"); fi
done
if ((${#tests[@]} < 4 || ${#checks[@]} < 1)); then
  echo "check-all self-test: the runner lists ${#tests[@]} self-tests and ${#checks[@]} checks; the cases need four and one" >&2
  exit 1
fi
# The four self-tests the cases are about; every other one names a file of its own under src/.
by_file="${tests[0]}" no_line="${tests[1]}" by_dir="${tests[2]}" missing="${tests[3]}"
others="${tests[*]:4}"

# stub <dir> <script> <inputs or empty> — a script that prints its name, with an Inputs line.
stub() {
  {
    printf '#!/usr/bin/env bash\n'
    [[ -n "$3" ]] && printf '# Inputs: %s\n' "$3"
    printf 'echo "RAN %s"\n' "$2"
  } > "$1/$2"
}

# repo <name> — the runner and its stubs committed on main, a branch 'feature' checked out.
# Prints its path.
repo() {
  local dir="$work/$1" s
  mkdir -p "$dir/scripts" "$dir/src" "$dir/lib"
  cp "$RUNNER" "$dir/scripts/check-all.sh"
  mkdir -p "$dir/scripts/lib" && cp "$ROOT/scripts/lib/git.sh" "$ROOT/scripts/lib/bash.sh" "$dir/scripts/lib/"
  for s in "${checks[@]}"; do stub "$dir" "$s" ""; done
  for s in "${tests[@]}"; do
    case "$s" in
      "$by_file") stub "$dir" "$s" "src/by-file.sh" ;;
      "$no_line") stub "$dir" "$s" "" ;;
      "$by_dir") stub "$dir" "$s" "lib/" ;;
      "$missing") stub "$dir" "$s" "src/by-file.sh gone/" ;;
      *) stub "$dir" "$s" "src/$(basename "$s")" ;;
    esac
    : > "$dir/src/$(basename "$s")"
  done
  : > "$dir/src/by-file.sh"
  : > "$dir/lib/x.sh"
  git -C "${dir:?}" init -q -b main
  g "$dir" add -A
  g "$dir" commit -q -m init
  git -C "${dir:?}" switch -q -c feature
  echo "$dir"
}

# expect <name> <dir> <ran> <skipped> [args...] — run the runner with the args; it must exit 0,
# every script of the list <ran> must have run, and none of the list <skipped>.
expect() {
  local name="$1" dir="$2" ran="$3" skipped="$4"
  shift 4
  local out rc s ok=1
  out="$(bash "$dir/scripts/check-all.sh" "$@" 2>&1)"; rc=$?
  ((rc == 0)) || ok=0
  for s in $ran; do [[ "$out" == *"RAN $s"* ]] || ok=0; done
  for s in $skipped; do [[ "$out" != *"RAN $s"* ]] || ok=0; done
  if ((ok)); then
    passed=$((passed + 1))
    return
  fi
  failed=$((failed + 1))
  echo "FAIL: $name (exit $rc)" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$out" >&2
}

# expect_exit <name> <code> <dir> [args...] — run the runner; it must exit with the code.
expect_exit() {
  local name="$1" want="$2" dir="$3"
  shift 3
  local rc
  bash "$dir/scripts/check-all.sh" "$@" > "$work/out" 2>&1; rc=$?
  if ((rc == want)); then
    passed=$((passed + 1))
    return
  fi
  failed=$((failed + 1))
  echo "FAIL: $name (expected exit $want, got $rc)" >&2
  sed 's/^/    /' "$work/out" >&2
}

# --- cases ---------------------------------------------------------------------------------

d="$(repo full)"
expect "without --changed everything runs" "$d" "${scripts[*]}" ""

# The bash floor (NUC-checks-are-bash §1): below it the runner stops before any check and names
# both versions; at it, the guard says nothing.
# Verifies: NUC-checks-are-bash
d="$(repo old-bash)"
out="$(BASH_GUARD_VERSION=3.2 bash "$d/scripts/check-all.sh" 2>&1)"; rc=$?
if ((rc == 2)) && [[ "$out" == *"need bash 4.4 or later"* && "$out" == *"this is bash 3.2"* && "$out" != *"RAN "* ]]; then
  passed=$((passed + 1))
else
  failed=$((failed + 1)); echo "FAIL: a bash below 4.4 stops the runner before any check (exit $rc)" >&2
fi
out="$(BASH_GUARD_VERSION=4.4 bash "$d/scripts/check-all.sh" 2>&1)"
if [[ "$out" != *"need bash"* && "$out" == *"RAN "* ]]; then
  passed=$((passed + 1))
else
  failed=$((failed + 1)); echo "FAIL: bash 4.4 passes the guard silently" >&2
fi

d="$(repo untouched)"
expect "--changed on an unchanged branch runs the checks and the self-tests without a line or with a missing input" \
  "$d" "${checks[*]} $no_line $missing" "$by_file $by_dir $others" --changed

d="$(repo file)"
echo change > "$d/src/by-file.sh"
expect "--changed runs a self-test whose input file changed uncommitted" \
  "$d" "$by_file" "$by_dir $others" --changed

d="$(repo committed)"
echo change > "$d/lib/x.sh"
g "$d" commit -q -am change
expect "--changed runs a self-test whose input directory changed in a commit" \
  "$d" "$by_dir" "$by_file $others" --changed

d="$(repo untracked)"
: > "$d/lib/new.sh"
expect "--changed counts an untracked file" "$d" "$by_dir" "$by_file $others" --changed

d="$(repo special-untracked)"
: > "$d/lib/ä.sh"
expect "--changed reads an untracked path with a special character" "$d" "$by_dir" "$by_file $others" --changed

d="$(repo special-committed)"
printf x > "$d/lib/a \"b\".sh"
g "$d" add -A
g "$d" commit -q -m quote
expect "--changed reads a committed path with a quote" "$d" "$by_dir" "$by_file $others" --changed

d="$(repo itself)"
echo "# edited" >> "$d/$by_file"
expect "--changed runs a self-test that itself changed" "$d" "$by_file" "$by_dir $others" --changed

d="$(repo prefix)"
: > "$d/library.sh"
expect "--changed reads a directory input as a directory, not as a prefix" "$d" "" "$by_dir" --changed

d="$(repo origin-main)"
git -C "${d:?}" update-ref refs/remotes/origin/main main
echo change > "$d/lib/x.sh"
g "$d" commit -q -am change
git -C "${d:?}" branch -f main feature
expect "--changed compares with origin/main, not with a local main moved to the branch" \
  "$d" "$by_dir" "$by_file $others" --changed

d="$(repo on-main)"
git -C "${d:?}" switch -q main
expect "--changed on main runs everything" "$d" "${scripts[*]}" "" --changed

# The checks run side by side; their output follows the order of the list, the first check
# finishing last included, and one at a time on CHECK_ALL_JOBS=1.
d="$(repo order)"
echo "sleep 0.5" >> "$d/${scripts[0]}"
want="$(printf 'RAN %s\n' "${scripts[@]}")"
for jobs in "" 1; do
  got="$(CHECK_ALL_JOBS="$jobs" bash "$d/scripts/check-all.sh" 2>&1 | grep -oE 'RAN [^ ]+')"
  check "the output follows the order of the list${jobs:+ on CHECK_ALL_JOBS=$jobs}" \
    test "$got" = "$want"
done

# A passing check shows its last line and what it skipped, a sensor its first line and how many
# more it has, one that fails all it prints, and --verbose everything.
sensor=""
for s in "${checks[@]}"; do [[ "$s" == scripts/sensor-*.sh ]] && { sensor="$s"; break; }; done
d="$(repo output)"
printf 'echo "DETAIL %s"\n' "${tests[0]}" > "$work/detail"
cat "$work/detail" "$d/${tests[0]}" > "$work/stub" && cp "$work/stub" "$d/${tests[0]}"
out="$(bash "$d/scripts/check-all.sh" 2>&1)"
check "a passing check shows its label and its last line" \
  grep -qx "ok: $(grep -m1 -F "${tests[0]}" "$RUNNER" | cut -d'"' -f2) ([0-9][0-9]* s) — RAN ${tests[0]}" <<< "$out"
check "a passing check hides the rest" test "${out/DETAIL/}" = "$out"
out="$(bash "$d/scripts/check-all.sh" --verbose 2>&1)"
check "--verbose shows all a passing check prints" grep -qF "DETAIL ${tests[0]}" <<< "$out"
printf 'echo "DETAIL %s"\nexit 1\n' "${tests[1]}" >> "$d/${tests[1]}"
out="$(bash "$d/scripts/check-all.sh" 2>&1)"
check "a failing check shows all it prints" grep -qF "DETAIL ${tests[1]}" <<< "$out"
check "the runner lists a sensor" test -n "$sensor"
printf 'echo "DETAIL %s"\n' "$sensor" > "$work/detail"
cat "$work/detail" "$d/$sensor" > "$work/stub" && cp "$work/stub" "$d/$sensor"
printf 'echo "ShellCheck skipped"\n' > "$work/detail"
cat "$work/detail" "$d/${tests[2]}" > "$work/stub" && cp "$work/stub" "$d/${tests[2]}"
out="$(bash "$d/scripts/check-all.sh" 2>&1)"
check "a sensor shows its headline and counts the rest" \
  grep -q "sensor: $(grep -m1 -F "$sensor" "$RUNNER" | cut -d'"' -f2) ([0-9][0-9]* s) — DETAIL $sensor (+1 line; --verbose shows them)" <<< "$out"
check "a sensor hides the rest of its report" test "${out/RAN $sensor/}" = "$out"
check "a passing check keeps a line that says it skipped something" \
  grep -qxF "    ShellCheck skipped" <<< "$out"
required="$(grep -m1 -E '^run "[^"]*" scripts/sensor-[^ ]+ --require' "$RUNNER")"
check "a sensor run with --require shows its line as a check does" \
  grep -qx "ok: $(cut -d'"' -f2 <<< "$required") ([0-9][0-9]* s) — RAN $(grep -oE 'scripts/sensor-[^ ]+' <<< "$required")" <<< "$out"
out="$(bash "$d/scripts/check-all.sh" --verbose 2>&1)"
check "--verbose shows a sensor's report in full" grep -qF "RAN $sensor" <<< "$out"

# Each check shows the whole seconds it ran after its label, and the run names the slowest: a
# check that sleeps two seconds shows at least two, and no other is named. A check skipped in
# changed mode shows no time.
d="$(repo times)"
echo "sleep 2" >> "$d/${tests[3]}"
label="$(grep -m1 -F "${tests[3]}" "$RUNNER" | cut -d'"' -f2)"
out="$(bash "$d/scripts/check-all.sh" 2>&1)"
secs="$(sed -n "s/^ok: $label (\([0-9]*\) s) — .*/\1/p" <<< "$out")"
check "a check shows the seconds it ran" test "${secs:-0}" -ge 2
check "every check that ran shows its time" \
  test "$(grep -cE '^(ok|sensor): .* \([0-9]+ s\)' <<< "$out")" -eq "${#scripts[@]}"
check "the run names the slowest check" grep -qx "Slowest: $label, [0-9][0-9]* s; the run took [0-9][0-9]* s." <<< "$out"
out="$(bash "$d/scripts/check-all.sh" --changed 2>&1)"
check "a check skipped in changed mode shows no time" \
  grep -qE "^ok: [^(]* — skipped — neither it nor its inputs changed" <<< "$out"

# at_once <dir> <jobs> — the most checks the runner had running at once with CHECK_ALL_JOBS at
# jobs: each stub notes a directory of its own while it runs, and how many there are.
at_once() {
  local s
  mkdir -p "$1/running"
  for s in "${scripts[@]}"; do
    # shellcheck disable=SC2016 # the stub's variables, not this script's
    printf 'mkdir "%s/running/$$"; ls "%s/running" | wc -l >> "%s/counts"; sleep 0.1; rmdir "%s/running/$$"\n' \
      "$1" "$1" "$1" "$1" >> "$1/$s"
  done
  : > "$1/counts"
  CHECK_ALL_JOBS="$2" bash "$1/scripts/check-all.sh" > /dev/null 2>&1
  sort -n "$1/counts" | tail -n 1 | tr -d ' '
}

d="$(repo capped)"
check "CHECK_ALL_JOBS=2 runs no more than two checks at once" test "$(at_once "$d" 2)" -le 2
d="$(repo uncapped)"
check "the checks run side by side" test "$(at_once "$d" "${#scripts[@]}")" -gt 2

d="$(repo jobs-zero)"
CHECK_ALL_JOBS=0 expect_exit "CHECK_ALL_JOBS=0 exits 2" 2 "$d"

# A runner stopped by TERM stops the checks it started and waits for them: none finishes after
# it, and one that cleans up on TERM has done so when the runner returns.
d="$(repo stopped)"
# shellcheck disable=SC2016 # the stub's variable, not this script's
printf 'trap '\''sleep 0.3; touch "%s/cleaned"; exit 1'\'' TERM; sleep 5 & wait $!\n' "$d" \
  >> "$d/${scripts[0]}"
for s in "${scripts[@]}"; do
  printf 'touch "%s/started"; sleep 1; touch "%s/finished"\n' "$d" "$d" >> "$d/$s"
done
bash "$d/scripts/check-all.sh" > /dev/null 2>&1 &
runner=$!
for _ in 1 2 3 4 5 6 7 8 9 10; do [[ -e "$d/started" ]] && break; sleep 0.1; done
kill -TERM "$runner"
wait "$runner"; rc=$?
check "a runner stopped by TERM exits 143" test "$rc" -eq 143
check "and had started a check" test -e "$d/started"
check "and returns once a check that cleans up on TERM has done so" test -e "$d/cleaned"
sleep 1.2
check "and no check it started finishes after it" test ! -e "$d/finished"

d="$(repo unknown)"
expect_exit "an unknown argument exits 2" 2 "$d" --everything

d="$(repo red)"
printf 'exit 1\n' >> "$d/${checks[0]}"
expect_exit "--changed fails on a red check" 1 "$d" --changed

# One run at a time: a run takes the lock and removes it when it ends; a second run waits while a
# live run holds it and says so; a lock whose run has ended is taken over; a run beneath the one
# that holds the lock takes none. Each case names a lock of its own, and none inherits the holder
# of a check-all.sh that runs this self-test.
# locked <lock> <dir> [env...] — run the runner on the lock without an inherited holder.
locked() {
  local lock="$1" dir="$2"
  shift 2
  env -u CHECK_ALL_LOCK_HOLDER CHECK_ALL_LOCK="$lock" "$@" bash "$dir/scripts/check-all.sh" 2>&1
}
d="$(repo lock)"
# shellcheck disable=SC2016 # expanded by the stub when it runs
echo 'echo "HOLDER ${CHECK_ALL_LOCK_HOLDER:-none}"' >> "$d/${checks[0]}"
out="$(locked "$work/lock-free" "$d")"; rc=$?
check "a run takes a free lock and passes" test "$rc" -eq 0
check "and hands its checks its own process id as the holder" grep -qE "HOLDER [0-9]+" <<< "$out"
check "and removes the lock when it ends" test ! -e "$work/lock-free"
# The holder releases its lock as a run does when it ends: it removes the directory.
mkdir "$work/lock-held"
(sleep 2; rm -rf "$work/lock-held") & holder=$!
echo "$holder" > "$work/lock-held/pid"
start=$SECONDS
out="$(locked "$work/lock-held" "$d")"; rc=$?
check "a run waits while a live run holds the lock, and then passes" \
  test "$rc" -eq 0 -a $((SECONDS - start)) -ge 1
check "and says that it waits, naming the run and the lock" \
  grep -qF "waits for run $holder to end, which holds the lock $work/lock-held" <<< "$out"
check "and takes the lock its holder released, not over it" \
  test -z "$(grep -F 'takes over' <<< "$out")" -a ! -e "$work/lock-held"
wait "$holder"
true & ended=$!
wait "$ended"
mkdir "$work/lock-stale" && echo "$ended" > "$work/lock-stale/pid"
out="$(locked "$work/lock-stale" "$d")"; rc=$?
check "a run takes over a lock whose run has ended, says so, and passes" \
  test "$rc" -eq 0 -a -n "$(grep -F "takes over the lock $work/lock-stale of run $ended" <<< "$out")"
# Whether it waited, it says, not the clock: under the load of the normalize skill's self-test,
# which runs every self-test at once, a run that waits for nothing can take two seconds.
mkdir "$work/lock-own" && echo "$$" > "$work/lock-own/pid"
out="$(locked "$work/lock-own" "$d" CHECK_ALL_LOCK_HOLDER=$$)"; rc=$?
check "a run beneath the holder neither waits nor removes the lock" \
  test "$rc" -eq 0 -a -z "$(grep -F 'waits for run' <<< "$out")" -a -e "$work/lock-own/pid"

# --- summary -------------------------------------------------------------------------------

summary "check-all self-test"
