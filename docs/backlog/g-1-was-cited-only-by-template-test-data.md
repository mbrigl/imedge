# G-1 was cited only by test data of the template

**Observed.** Before the take-up of NUC v0.15.0, the traceability check counted
[G-1](../SPECIFICATION.md) as cited. Its only citations were rows of
`scripts/fixtures/check-traceability.txt`, the template's table of cases for that check, whose
trees write a `Verifies:` marker of `G-1` as data. The table left with the template's
`scripts/`, and `nuc check` now lists G-1 among the criteria without a test, beside G-3, G-5,
G-6, and G-11. No test of the workspace cites G-1, though the scenario tests replay recorded
walks against golden files.

**Where.** `docs/SPECIFICATION.md` (G-1), the tests under `crates/` that replay a walk against a
scenario's golden file, and the summary line of `nuc check`.

**Next.** Decide whether a test of the workspace verifies G-1 and add its marker, or keep G-1
among the criteria pending a test.
