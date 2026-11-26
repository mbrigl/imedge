# The setup self-test read the scaffold's steps 6 and 7 from the tree

A finding about the template (NUC-template-learns-from-projects §1), for the next design revision
to draft.

**Observed.** `scripts/test-template-setup.sh` asserted that `--open` lists step 6 (no job of the
toolchain in `checks.yml`) and step 7 (no golden path in `docs/ARCHITECTURE.md`) on the
repository itself. Once a project lays down its toolchain job and golden path while
`TEMPLATE-SETUP.md` still exists, as step 6 and 7 ask, the self-test fails, and
`scripts/check-all.sh` stays red until the setup closes. The ticket
`rust-migration/05-workspace-and-gates` changed the assertion to read a fixture of the scaffold's
state instead.

**Where.** `scripts/test-template-setup.sh`, the cases "--open on the scaffold does not list".

Drafted: 2026-11-26
