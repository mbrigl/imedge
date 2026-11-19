#!/usr/bin/env bash
#
# Measures the baseline of the PHP node: every figure of Q-1 on this machine, with the resource
# that limited each one, in one command.
#
# It runs bench/baseline.py inside the Dev Container: MariaDB, snmpsim, and the PHP node with its
# Redis instances and rrdcached run as processes there (OPS-rust-devcontainer-image §3, §5). The
# container needs bench/setup.sh once; the postCreateCommand runs it. The first run clones the PHP
# node at the commits of bench/php-node.json into .scratch/bench/php, which git ignores.
#
# A run takes minutes: per step of the ramp the warm-up and the window, then a discovery of a /16
# and a backlog of changes through the ingest of the central database. It writes the report as
# JSON and Markdown; --compare holds the figures against an earlier report and fails on one that
# deviates more than 10 percent. It costs far more than a run of the checks, so it runs on a
# human's instruction only (NUC-checks-are-bash §7); its self-test is
# scripts/test-bench-baseline.sh.
#
# Usage:
#     scripts/bench-baseline.sh [--root <dir>] [--steps <list>] [--warmup <seconds>]
#                               [--max-warmup <seconds>] [--reference <targets>]
#                               [--window <seconds>] [--out <file>] [--compare <report>]
#                               [--walk <snmprec>]
# --steps       the numbers of targets of the ramp, comma-separated
#               (default 250,500,1000,2000,4000,8000)
# --warmup      seconds each step runs at least before it is measured (default 30)
# --max-warmup  seconds a step waits at most for the node to create its RRD files (default 180)
# --reference   the step whose latency, CPU, and memory the report gives (default 1000)
# --window      seconds each step is measured (default 60)
# --out         the JSON report; the Markdown report lands beside it (default .scratch/bench/)
# --compare     an earlier JSON report; exit 1 when a figure deviates more than 10 percent
# --walk        a recorded walk to replay instead of the sample data
# Exit code 0 when every figure was measured (and, with --compare, every figure is within 10
# percent), 1 otherwise, 2 on an unknown argument.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/bench-baseline.sh [--root <dir>] [--steps <list>] [--warmup <seconds>] [--max-warmup <seconds>] [--reference <targets>] [--window <seconds>] [--out <file>] [--compare <report>] [--walk <snmprec>]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"

pass=()
while (($#)); do
  case "$1" in
    --steps | --warmup | --max-warmup | --reference | --window | --out | --compare | --walk)
      (($# >= 2)) || { echo "bench-baseline.sh: '$1' needs a value — usage: $usage" >&2; exit 2; }
      pass+=("$1" "$2")
      shift 2
      ;;
    *) break ;;
  esac
done
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

exec python3 "$ROOT/bench/baseline.py" run "${pass[@]}"
