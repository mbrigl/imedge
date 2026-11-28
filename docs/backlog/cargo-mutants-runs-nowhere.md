# No workflow runs cargo-mutants

**Observed.** OPS-rust-stable-cargo §12 has mutation testing with cargo-mutants run weekly on a
schedule, and its *Enforcement* says that clause is not yet enforced and that a follow-up adds the
schedule. No workflow, script, or ticket runs cargo-mutants, so the follow-up was tracked nowhere.
Found by the whole-branch review of the documents of 2026-11-27 (should-fix 3).

**Where.** `.github/workflows/` (the weekly `schedule` of `checks.yml` would carry it) and
`docs/adr/OPS-rust-stable-cargo.md` (*Enforcement*).
