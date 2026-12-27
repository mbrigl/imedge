# The project's rule shell/adapter-mode repeats nuc's shell/mode

**Observed.** The project's check `scripts/check-shell-rules.sh` holds the scripts
`.github/scripts/*.sh` to the mode 100755 by its rule `shell/adapter-mode`, as nuc's rule
`shell/mode` held only those under `scripts/`. From nuc 0.15.0 on, `shell/mode` holds
`.github/scripts/*.sh` too (the notes of nuc-tools v0.15.0, hivevm/nuc-tools#229 point 4). So the
project's rule decides what nuc's decides already, and its header gives a reason that no longer
holds. The review of the take-up of v0.17.0 found it on 2026-12-26.

**Where.** `scripts/check-shell-rules.sh` (the rule and its header), its cases in
`scripts/fixtures/check-shell-rules.txt`, `scripts/test-check-shell-rules.sh`, and the paragraph
of `CONTRIBUTING.md` on the project's own scripts.

**What decides it.** Whether nuc's `shell/mode` covers every path the project's rule holds, a
symbolic link and a file in conflict included. Then the rule, its cases, and its mention in
`CONTRIBUTING.md` go.
