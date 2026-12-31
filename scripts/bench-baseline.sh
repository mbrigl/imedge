#!/usr/bin/env bash
#
# Measures the baseline of the PHP node: every figure of Q-1 on this machine, with the resource
# that limited each one, in one command.
#
# It runs bench/baseline.py inside the Dev Container: MariaDB, snmpsim, and the PHP node with its
# Redis instances and rrdcached run as processes there
# (OPS-devcontainer-carries-arm64-musl-headers §4, §6). The container needs bench/setup.sh once;
# the postCreateCommand runs it. The first run clones the PHP node at the commits of
# bench/php-node.json into .scratch/bench/php, which git ignores.
#
# One command makes two measurement runs back to back, on one boot of the host, and compares
# them (criterion 2 of the baseline). Each run measures a discovery of a /16, a backlog of
# changes through the ingest of the central database, and a capacity search over targets: the
# fixed steps, then steps --factor apart until the node no longer sustains polling or storing,
# then a bisection down to --resolution, restarting the node after a step that collapsed it.
# Before a step, a warm-up lets the node create the RRD files of its new targets and keeps
# them, so every step is measured with all files in place.
#
# A run takes about 1.5–2 hours and at its peak up to about 880 GiB on the file system of
# --workdir, which a free-space check checks first; the RRD files are removed after each run,
# the logs stay under <workdir>/run-<n>. The first failed load of a bracket is measured twice
# before it counts, and a restart that loses RRD files or their mapping aborts the run. The
# working directory is removed only when it carries the harness's marker and no process names
# it, and <workdir>.lock refuses a second series on it. Each run writes its report as JSON
# and Markdown, <out>-1.json and <out>-2.json, with the kernel and the boot it ran on; the
# comparison lands in <out>-2-compare.md. It decides criterion 2 only for quiet runs of one
# boot. --compare holds the last run against an earlier report and refuses one of another boot
# unless --across-boots is given, which compares without deciding. --compare-build holds it
# against a report of another build, apart from criterion 2, and judges each figure only in the
# direction that is worse. A run costs far more than a run of the checks, so it runs on a human's
# instruction only, and no [[check]] table declares it (OPS-baseline-benchmark-on-instruction);
# its self-test is scripts/test-bench-baseline.sh.
#
# Usage:
#     scripts/bench-baseline.sh [--root <dir>] [--workdir <dir>] [--runs <n>] [--steps <list>]
#                               [--factor <f>] [--resolution <share>] [--max-targets <n>]
#                               [--warmup-chunk <targets>] [--warmup <seconds>]
#                               [--max-warmup <seconds>] [--reference <targets>]
#                               [--window <seconds>] [--simulators <n>] [--changes <n>]
#                               [--out <file>] [--compare <report>] [--compare-build <report>]
#                               [--across-boots] [--walk <snmprec>] [--node <php|rust|hub>]
#                               [--rust-binary <path>] [--rust-commit <sha>] [--only <ingest>]
#                               [--hub-binary <path>] [--load-binary <path>] [--hub-nodes <n>]
#                               [--hub-rate <r>] [--hub-seconds <s>]
#                               [--hub-store <sqlite|mysql>] [--hub-log-bin]
# --workdir       the working directory of the run, a short path, as rrdcached needs its socket
#                 path under 108 bytes; it holds the RRD files (default /var/tmp/imedge-bench)
# --runs          measurement runs back to back, each compared with the first (default 2)
# --steps         the fixed steps of the ramp, comma-separated (default 250,500,1000,2000)
# --factor        the growth of each step above the fixed ones (default 1.25)
# --resolution    the bisection ends when the first failed load is at most this share above the
#                 last sustained one (default 0.03)
# --max-targets   the largest step of the ramp, and the base of the free-space check
#                 (default 12000)
# --warmup-chunk  targets the warm-up polls at a time to create their RRD files (default 2000)
# --warmup        seconds each step runs at least before it is measured (default 30)
# --max-warmup    seconds the warm-up of one chunk waits at most for its RRD files, a guard
#                 against a node that hangs (default 1800)
# --reference     the step whose latency, CPU, and memory the report gives (default 1000)
# --window        seconds each step is measured (default 60)
# --simulators    the snmpsim processes the targets are spread over (default 12)
# --changes       the changes of the backlog through the ingest (default 200000)
# --out           the JSON report; with two runs <out>-1.json and <out>-2.json, the Markdown
#                 reports beside them (default .scratch/bench/baseline.json)
# --compare       an earlier JSON report to hold the last run against (criterion 2)
# --compare-build a report of another build to hold the last run against, apart from criterion
#                 2: a figure worse beyond 10 percent fails, one that got better is reported and
#                 never fails; the result lands in <out>-builds.md
# --across-boots  compare with a report of another boot instead of refusing it, not deciding
# --walk          a recorded walk to replay instead of the sample data
# --node          the node measured: php (default); rust, the Rust node of --rust-binary under
#                 the same load and figures, which has no discovery and no central database yet;
#                 or hub, the Rust hub of --hub-binary in the store of --hub-store: the backlog
#                 of --changes over the hub link from one node of --load-binary (Q-1), then
#                 --hub-nodes nodes at --hub-rate changes per second in total for --hub-seconds
#                 (Q-6)
# --rust-binary   an imedge built with the Cargo feature bench (default target/release/imedge)
# --rust-commit   the commit --rust-binary was built from; without it the report names it unknown
# --only          ingest: the PHP node measures its ingest alone, for the comparison with the hub
# --hub-binary    the hub's program (default target/release/imedge-hub)
# --load-binary   the change sources of the hub (default target/release/imedge-hub-load)
# --hub-nodes     the edge nodes of the hub's load (default 100)
# --hub-rate      changes per second over all of them (default 1000)
# --hub-seconds   how long the hub's load runs (default 600)
# --hub-store     the hub's store: sqlite as it ships (default), or mysql, MySQL mode on a MariaDB
#                 of the run with the PHP hub's schema, for which --hub-binary is built with the
#                 Cargo feature mysql
# --hub-log-bin   MySQL mode: the server's binary log on, with sync_binlog=1
# The harness's --tolerance is not handed on: criterion 2 holds two quiet runs of one boot within
# 10 percent (bench/analysis.py), and a run of this wrapper decides it at that share only.
# The PHP node and the Rust node or hub are compared from one run of each in one quiet window
# with `python3 bench/baseline.py versus <php.json> <rust.json>`. The hub needs openssl for the
# certificates of its run.
# Exit code 0 when every figure the node measures was measured, every comparison decides
# criterion 2 as met, --compare-build decides and finds no figure worse beyond 10 percent and
# none it cannot compare, and for the hub when it held the scale of Q-6. Exit code 1 otherwise,
# also when a check refuses the run. Exit code 2 on an unknown argument, and on --rust-commit or
# --compare-build without --node rust.

set -uo pipefail

# shellcheck source-path=SCRIPTDIR source=lib/bash.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/bash.sh"
# shellcheck source-path=SCRIPTDIR source=lib/root.sh
source "$(dirname "${BASH_SOURCE[0]}")/lib/root.sh"
usage="scripts/bench-baseline.sh [--root <dir>] [--workdir <dir>] [--runs <n>] [--steps <list>] [--factor <f>] [--resolution <share>] [--max-targets <n>] [--warmup-chunk <targets>] [--warmup <seconds>] [--max-warmup <seconds>] [--reference <targets>] [--window <seconds>] [--simulators <n>] [--changes <n>] [--out <file>] [--compare <report>] [--compare-build <report>] [--across-boots] [--walk <snmprec>] [--node <php|rust|hub>] [--rust-binary <path>] [--rust-commit <sha>] [--only <ingest>] [--hub-binary <path>] [--load-binary <path>] [--hub-nodes <n>] [--hub-rate <r>] [--hub-seconds <s>] [--hub-store <sqlite|mysql>] [--hub-log-bin]"
enter_root "${BASH_SOURCE[0]}" "$usage" "$@"
set -- "${ARGS[@]}"

pass=()
while (($#)); do
  case "$1" in
    --workdir | --runs | --steps | --factor | --resolution | --max-targets | --warmup-chunk \
      | --warmup | --max-warmup | --reference | --window | --simulators | --changes | --out \
      | --compare | --compare-build | --walk | --node | --rust-binary | --rust-commit | --only \
      | --hub-binary | --load-binary | --hub-nodes | --hub-rate | --hub-seconds | --hub-store)
      (($# >= 2)) || { echo "bench-baseline.sh: '$1' needs a value — usage: $usage" >&2; exit 2; }
      pass+=("$1" "$2")
      shift 2
      ;;
    --across-boots | --hub-log-bin)
      pass+=("$1")
      shift
      ;;
    *) break ;;
  esac
done
rest_args "${BASH_SOURCE[0]}" "$usage" 0 "$@"

exec python3 "$ROOT/bench/baseline.py" run "${pass[@]}"
