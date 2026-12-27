# The table Install check decides nothing in the gate

**Observed.** The `[[check]]` table `Install check` of `nuc.toml` runs `scripts/check-install.sh`
without arguments. Without `--image` or `--in-container` the script skips itself and exits 0, in the
gate and in CI's `nuc gate --ci` alike, as the case of `scripts/fixtures/check-install.txt` on the
skip pins. The installation is decided in the table `Build, test, and lint`, where
`scripts/check-build.sh` runs the script with `--image` for each distribution the specification
names, when the variable `CHECK_BUILD_CI` turns its `--install` on in CI. So the table claims a
check the gate does not make, as OPS-baseline-benchmark-on-instruction says of a table with a guard
among its alternatives. The audit of the project's scripts found it on 2026-12-27.

**Where.** `nuc.toml` (the table and its comment), `scripts/check-install.sh` (the skip),
`scripts/check-build.sh` (the function `installations`), and the text of `docs/ARCHITECTURE.md`
on the install check.

**What decides it.** The maintainer chooses one:

- the table goes, and the comment of the table `Build, test, and lint` names the install check it
  runs; whether that table then declares the install check as NUC-checks-run-by-nuc §2 asks is for
  the review of that change to judge;
- the table stays, and its comment says that it shows the skip only, with the reason;
- a project ADR records where the install check runs.
