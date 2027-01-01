# A pipe into grep -q in a library of scripts/lib/ goes unreported

**Observed.** nuc's rule `shell/grep-q-pipefail` flags a `| grep -q` only in a file that holds a
line with `pipefail` itself. The libraries of `scripts/lib/` hold none, though each script that
sources them runs under `set -uo pipefail`, so the form fails there as it does in the script. The
project's own rule in `scripts/check-shell-rules.sh`, since merged into `scripts/check-shell.sh`,
reported it in every script of the project's own, the libraries of `scripts/lib/` among them. The
change for issue #89 of 2027-01-01 drops that rule, since nuc holds the same rule. No library holds
the form today. The review of that change found the gap, and the maintainer accepted it.

**Where.** `scripts/lib/*.sh`, and any other file a script sources. The rule is nuc's
(hivevm/nuc-tools). It reads the file alone, not the scripts that source it.

**What decides it.** The maintainer chooses one:

- a finding to hivevm/nuc-tools: the rule also reads a file a script with pipefail sources, or a
  file with the `# shellcheck shell=bash` directive of a library;
- a check of the project's own for `scripts/lib/`, declared by a `[[check]]` table;
- the gap stays, since the libraries change seldom and their review reads them.
