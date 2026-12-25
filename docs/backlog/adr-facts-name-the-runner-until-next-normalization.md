# Five accepted ADRs name the runner that template release v0.15.0 removed

**Observed.** The take-up of NUC v0.15.0 removed `scripts/check-all.sh` and the template's scripts
under `scripts/`. `nuc gate` runs the list nuc carries, the project's own checks are `[[check]]`
tables of `nuc.toml`, and a script no table declares runs on instruction. Five accepted ADRs still
state the old mechanism. An accepted ADR is not rewritten outside a normalization
([NUC-decisions-are-proposed-then-accepted §6](../adr/NUC-decisions-are-proposed-then-accepted.md)).
In the reading of the take-up, none of the facts changes a decision, only the mechanism that
carries it. So the maintainer decided on 2026-12-25 that they wait here for the next normalization,
as the three facts of
[adr-facts-stale-until-next-normalization](adr-facts-stale-until-next-normalization.md) do:

- [OPS-outside-consumer-check-on-instruction](../adr/OPS-outside-consumer-check-on-instruction.md)
  names `scripts/check-all.sh` and its `# On instruction:` line in its *Applies to*, its
  *Context*, clauses 1 and 4, an alternative, and its *Enforcement*, with the rule
  `docs/check-lists` of `scripts/check-docs.sh`. Today no `[[check]]` table declares
  `scripts/check-outside-consumer.sh`, and the table `Outside consumer self-test` runs its
  self-test.
- [OPS-cargo-tests-name-all-failures](../adr/OPS-cargo-tests-name-all-failures.md) clause 8 says
  that `scripts/check-all.sh` runs `scripts/check-build.sh`, and its *Enforcement* names the rule
  `docs/check-lists` of `scripts/check-docs.sh`. Today the table `Build, test, and lint` runs it.
- [OPS-claude-code-splits-reviews](../adr/OPS-claude-code-splits-reviews.md) clause 10 stops a run
  where `scripts/check-all.sh` stays red on the `feat/` branch. Today `nuc gate` is that runner.
- The *Enforcement* of
  [OPS-devcontainer-carries-arm64-musl-headers](../adr/OPS-devcontainer-carries-arm64-musl-headers.md)
  names `scripts/check-devcontainer.sh`. Today the rules `devcontainer/` of nuc hold the Dev
  Container.
- [OPS-actions-by-major-tag](../adr/OPS-actions-by-major-tag.md) names
  `scripts/host/github/sensor-action-refs.sh` and its self-test in its *Enforcement*. Today the
  table `Action references` runs `nuc sense action-refs --require major-tag`, and
  `.github/scripts/test-action-refs.sh` cites the ADR.

**Where.** The five ADRs above, `nuc.toml`, and `.github/scripts/test-action-refs.sh`.

**Next.** The next normalization restates each fact to `nuc gate` and the tables of `nuc.toml`.
Should one of them be needed sooner, supersede its ADR through `propose-adr` instead.
