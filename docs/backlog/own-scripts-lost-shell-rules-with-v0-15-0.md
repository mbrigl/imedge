# The project's own scripts lost the shell rules root and bash-floor with v0.15.0

**Observed.** Up to template release v0.14.5, `scripts/check-shell.sh` held every script under
`scripts/` to rules beside ShellCheck. The take-up of NUC v0.15.0 removed the script, and nuc
0.13.0 ports only `shell/mode` of them; `nuc explain shell/root` knows no such rule. What no check
holds any more, on the project's own scripts:

- `shell/root`, with its reasons `missing`, `unrooted`, `valued`, and `verbose`: a script that
  takes its root through `enter_root` of `scripts/lib/root.sh` and writes each valued option of
  its usage as `--<name> <value>`. Thirteen own scripts source `root.sh`.
- `shell/bash-floor`: a script that sources `lib/bash.sh` or `lib/selftest.sh` stops below
  bash 4.4 with exit 2.
- The refusal of `sed -i` and of a pipe into `grep -q`.
- `scripts/test-git-hooks.sh`, which held that `bash.sh` clears the `GIT_*` variables a hook
  sets. The project's copy of `bash.sh` still does, and no test holds it.

`shell/mode` holds `scripts/*.sh`, not `.github/scripts/*.sh`. The rule `docs/check-lists`
reports nothing on a tree without the runner, so a new own script that no `[[check]]` table
declares runs on instruction only, unseen. The notes of v0.15.0 do not list these rules among
what leaves without a successor. `CONTRIBUTING.md` says that the review holds `shell/root` now.

**Where.** `scripts/lib/root.sh`, `scripts/lib/bash.sh`, the scripts under `scripts/` and
`.github/scripts/`, `nuc.toml`, and the section on scripts of `CONTRIBUTING.md`.

**Next.** Decide whether the project carries a check of its own for these rules, ported from
`scripts/check-shell.sh` of v0.14.5, or waits for nuc to port them. Either way, a template finding
for `hivevm/nuc` can name the gap, which only a human sends
([NUC-template-learns-from-projects](../adr/NUC-template-learns-from-projects.md)).
