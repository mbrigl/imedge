# Five accepted ADRs name CI jobs and a path that NUC v0.14.0 replaced

**Observed.** The take-up of NUC v0.14.0 (pull request #33, 2026-12-20) made CI one job, `checks`,
which calls `scripts/check-all.sh --ci`. It moved `sensor-action-refs.sh` to the adapter of the
host. Five accepted ADRs still name what stood before. No decision is wrong, only the names are:

- `OPS-devcontainer-carries-arm64-musl-headers`: "the build job" in *Applies to*, the context,
  the decision with its clause 7, the *Latitude*, and the consequences. The job `checks` installs
  `musl-dev:arm64` now. This is the only one whose binding text is stale.
- `OPS-cargo-tests-name-all-failures`: "the build job" in the *Enforcement*.
- `OPS-node-and-hub-released-apart`: "The build job of `.github/workflows/checks.yml`" in the
  sources.
- `OPS-trap-socket-passed-by-systemd`: "in the install job" in the *Enforcement*.
  `scripts/check-build.sh --install` runs `scripts/check-install.sh` in the job `checks`.
- `OPS-actions-by-major-tag`: `scripts/sensor-action-refs.sh` in the *Enforcement*, which is
  `scripts/host/github/sensor-action-refs.sh` now.

**Where.** The five files under `docs/adr/`, and the row of the first one in `docs/adr/README.md`.

**Next.** Nobody may edit an accepted ADR in place
([NUC-decisions-are-proposed-then-accepted §6](../adr/NUC-decisions-are-proposed-then-accepted.md)).
Correct each name when its ADR is superseded for a reason of its own, or all five in the next
normalization, which waits until `docs/plan/` holds no ticket
([NUC-decisions-are-proposed-then-accepted §8](../adr/NUC-decisions-are-proposed-then-accepted.md)).
