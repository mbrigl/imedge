#!/usr/bin/env bash
#
# Self-test of scripts/sensor-mutants.sh.
#
# The cases of scripts/fixtures/sensor-mutants.txt each build a fixture repository with a crate
# whose tests do not decide its two functions, change it in a second commit, and run the sensor on
# the range: it mutates the functions the range changed, those alone, and reports the survivors.
# The cases of its own below hold a head other than HEAD, the list, the shards and the lists
# they keep, a run stopped by a TERM, the removal of its worktree, and the exit codes of a wrong
# argument and of a missing cargo-mutants. No case holds the effect of --timeout, which
# cargo-mutants applies.
#
# The cases that run cargo-mutants need it and the Rust toolchain; where cargo-mutants is missing
# they are skipped with a notice, as in the Dev Container, and the self-test job of
# .github/workflows/mutants.yml runs them. Each fixture builds in its own target directory, which
# a CARGO_TARGET_DIR of the environment would otherwise share.
#
# Verifies: NUC-checks-run-by-nuc, OPS-cargo-tests-name-all-failures
# Inputs: scripts/sensor-mutants.sh scripts/fixtures/sensor-mutants.txt scripts/lib/
#
# Usage:
#     scripts/test-sensor-mutants.sh
# Exit code 0 when every case passes, 1 otherwise.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/selftest.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/selftest.sh"
SENSOR="$ROOT/scripts/sensor-mutants.sh"
unset CARGO_TARGET_DIR

# git_in <dir> <git args...> — git in the fixture, with an identity.
git_in() {
  local dir="$1"; shift
  fixture "$dir"
  git -C "$dir" -c user.name=t -c user.email=t@example.invalid "$@"
}

# repo <name> — a fixture whose one commit holds the crate fx of the table's header, printed as
# its path.
repo() {
  local dir="$work/$1"
  mkdir -p "$dir/src"
  git -C "$dir" init -q -b main
  printf '%s\n' '[package]' 'name = "fx"' 'version = "0.1.0"' 'edition = "2021"' '' '[workspace]' \
    '' '[features]' 'extra = []' > "$dir/Cargo.toml"
  printf '%s\n' '/target/' 'Cargo.lock' > "$dir/.gitignore"
  echo "# fx" > "$dir/README.md"
  cat > "$dir/src/lib.rs" <<'EOF'
//! A fixture of the mutants sensor.

/// Whether a person of the age is an adult.
pub fn is_adult(age: u32) -> bool {
    let limit = 18;
    age >= limit
}

/// The number, doubled.
pub fn double(n: u32) -> u32 {
    let factor = 2;
    n * factor
}

/// The number, tripled.
#[cfg(feature = "extra")]
pub fn triple(n: u32) -> u32 {
    let factor = 3;
    n * factor
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adult() {
        assert!(is_adult(30));
    }

    #[test]
    fn two_doubled() {
        assert_eq!(double(2), 4);
    }

    #[cfg(feature = "extra")]
    #[test]
    fn two_tripled() {
        assert_eq!(triple(2), 6);
    }
}
EOF
  git_in "$dir" add -A
  git_in "$dir" commit -q -m base
  echo "$dir"
}

# edit <file> <sed script> — the file rewritten by the script, through a temporary file, since
# sed's in-place flag differs between GNU and BSD.
edit() { sed "$2" "$1" > "$1.tmp" && cat "$1.tmp" > "$1" && rm "$1.tmp"; }

# change <dir> <steps> — apply the steps of the table's header and commit them.
change() {
  local dir="$1" step lib="$1/src/lib.rs"
  local -a steps
  mapfile -t steps <<< "${2//; /$'\n'}"
  for step in "${steps[@]}"; do
    case "$step" in
      limit) edit "$lib" 's/let limit = 18;/let limit: u32 = 18;/' ;;
      factor) edit "$lib" 's/let factor = 2;/let factor: u32 = 2;/' ;;
      triple) edit "$lib" 's/let factor = 3;/let factor: u32 = 3;/' ;;
      decide) edit "$lib" 's/assert!(is_adult(30));/assert!(!is_adult(17) \&\& is_adult(18));/' ;;
      fail) edit "$lib" 's/assert_eq!(double(2), 4);/assert_eq!(double(2), 5);/' ;;
      readme) echo "A line more." >> "$dir/README.md" ;;
      *) echo "fixture table: no step '$step'" >&2; exit 2 ;;
    esac
  done
  git_in "$dir" commit -q -am change
}

# sensor <dir> [args...] — run the sensor on the fixture; sets OUT and RC.
sensor() {
  local dir="$1"; shift
  fixture "$dir"
  OUT="$(bash "$SENSOR" --root "$dir" "$@" 2>&1)"; RC=$?
}

# case_rc <name> <want> <field> — count one case: the exit code and the field of the last run.
case_rc() {
  if [[ "$RC" == "$2" ]] && table_holds "$OUT" "$3"; then passed=$((passed + 1)); return; fi
  failed=$((failed + 1))
  echo "FAIL: $1 (expected exit $2 with '$3', exit $RC)" >&2
  while IFS= read -r l; do printf '    %s\n' "$l"; done <<< "$OUT" >&2
}

tool=1
cargo mutants --version > /dev/null 2>&1 || tool=0
((tool)) || echo "Mutants sensor self-test: cargo-mutants is not installed — the cases that mutate skipped (the self-test job of mutants.yml runs them)."

# The table.
n=0
while IFS= read -r line; do
  [[ -n "$line" && "$line" != '#'* ]] || continue
  IFS=$'\x1f' read -r want field name steps <<< "${line// | /$'\x1f'}"
  n=$((n + 1))
  [[ "$field" == mutants/range:unchanged* ]] || ((tool)) || continue
  dir="$(repo "case-$n")"
  change "$dir" "$steps"
  sensor "$dir" HEAD~1
  case_rc "$name" "$want" "$field"
done < "$ROOT/scripts/fixtures/sensor-mutants.txt"

# A wrong argument, a base that is no commit, and a root that is no git repository exit 2.
dir="$(repo args)"
change "$dir" limit
sensor "$dir" --verbose
check "an unknown option exits 2" test "$RC" = 2
sensor "$dir" HEAD~1 HEAD extra
check "a third positional argument exits 2" test "$RC" = 2
sensor "$dir" no-such-commit
check "a base that is no commit exits 2" test "$RC" = 2
sensor "$dir" --shard 2/2 HEAD~1
check "a shard k/n with k not below n exits 2" test "$RC" = 2
sensor "$dir" --timeout soon HEAD~1
check "a time limit that is no number exits 2" test "$RC" = 2
sensor "$dir" HEAD~1 --output
check "an output without its directory exits 2" test "$RC" = 2
mkdir -p "$work/plain"
OUT="$(bash "$SENSOR" --root "$work/plain" HEAD 2>&1)"; RC=$?
check "a root that is no git repository exits 2" test "$RC" = 2

# A cargo that knows no subcommand mutants: the sensor names the tool it needs and exits 2.
mkdir -p "$work/bin"
printf '#!/usr/bin/env bash\nexit 101\n' > "$work/bin/cargo"
chmod +x "$work/bin/cargo"
OUT="$(PATH="$work/bin:$PATH" bash "$SENSOR" --root "$dir" HEAD~1 2>&1)"; RC=$?
check "without cargo-mutants it exits 2" test "$RC" = 2
check "without cargo-mutants it names it" grep -q cargo-mutants <<< "$OUT"

if ((tool)); then
  # A head other than HEAD: the range ends there, and a later commit is not read.
  change "$dir" factor
  sensor "$dir" HEAD~2 HEAD~1
  case_rc "a head other than HEAD bounds the range" 0 "mutants/survivor:missed @ is_adult"
  case_rc "a commit after the head is not read" 0 "!mutants/survivor:missed @ double"
  # --list lists the mutants of the changed functions alone, and mutates none.
  sensor "$dir" --list HEAD~2 HEAD~1
  case_rc "the list holds a mutant of the changed function" 0 "mutants/mutant:listed @ >= @ is_adult"
  case_rc "the list holds no mutant of a function left alone" 0 "!mutants/mutant:listed @ double"
  case_rc "the list mutates nothing" 0 "!mutants/survivor:missed @ is_adult"
  # Two shards deal out the mutants of a range that changes both functions, each once, and keep
  # their lists where --output names.
  sensor "$dir" --list HEAD~2
  all="$(grep -c 'mutants/mutant:listed' <<< "$OUT")"
  sensor "$dir" --list --shard 0/2 HEAD~2
  first="$(grep 'mutants/mutant:listed' <<< "$OUT" | sort)"
  sensor "$dir" --list --shard 1/2 HEAD~2
  second="$(grep 'mutants/mutant:listed' <<< "$OUT" | sort)"
  check "two shards list every mutant of the range" \
    test "$(printf '%s\n%s\n' "$first" "$second" | sort -u | grep -c .)" = "$all"
  check "two shards list no mutant twice" \
    test "$(printf '%s\n%s\n' "$first" "$second" | grep -c .)" = "$all"
  check "a shard lists fewer than the range" test "$(grep -c . <<< "$first")" -lt "$all"
  sensor "$dir" --shard 0/2 --output "$work/kept-0" HEAD~2
  sensor "$dir" --shard 1/2 --output "$work/kept-1" HEAD~2
  check "the two shards keep both survivors in their lists" \
    test "$(cat "$work"/kept-*/missed.txt | grep -cE ' in double$|replace is_adult')" = 2
  # A TERM, as from a time limit around the sensor, stops the run, keeps the lists written so far
  # where --output names, removes the worktree, and exits 143. cargo-mutants writes its lists from
  # its start; the test of is_adult takes two seconds a run, so the run has not ended when the
  # TERM comes.
  slow="$(repo slow)"
  edit "$slow/src/lib.rs" 's/fn an_adult() {/fn an_adult() { std::thread::sleep(std::time::Duration::from_secs(2));/'
  change "$slow" limit
  bash "$SENSOR" --root "$slow" --output "$work/stopped" HEAD~1 > "$work/stopped.log" 2>&1 &
  pid=$!
  for _ in $(seq 100); do
    grep -q . "$work"/slow/.git/worktrees/*/HEAD 2>/dev/null && break
    sleep 0.1
  done
  sleep 3
  kill -TERM "$pid"
  wait "$pid"; RC=$?
  check "a TERM stops the run with exit 143" test "$RC" = 143
  check "a TERM keeps the lists written so far" test -f "$work/stopped/caught.txt"
  check "a TERM removes the worktree" test "$(git -C "$slow" worktree list | wc -l)" = 1
  # The run leaves no worktree behind.
  check "the run removes its worktree" test "$(git -C "$dir" worktree list | wc -l)" = 1
fi

summary "Mutants sensor self-test"
