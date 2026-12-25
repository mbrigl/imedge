# The badges of the README point at the template's repository

**Observed.** The three badges below the title of `README.md`, of checks, release, and license,
link `hivevm/nuc`, the template's repository, not this project's. Step 1 of `TEMPLATE-SETUP.md`,
*Repository*, repoints them or deletes their lines; the setup has not reached that step here.
The take-up of NUC v0.15.0 met it: the setup's self-test `.github/scripts/test-setup.sh` read the
badges as the template's own tree, and its case of the refused close had to read the title
instead.

**Where.** `README.md`, lines 3 to 5, and step 1 of `TEMPLATE-SETUP.md`.

**Next.** Repoint the badges to `mbrigl/imedge`, or delete them, with step 1 of the setup.
