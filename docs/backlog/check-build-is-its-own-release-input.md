# The build check is its own release input, so any edit of it rebuilds the release binaries

**Observed.** The build check skips its step "Static release binaries" in a local run where the
stamp `target/check-build-static-release.stamp` holds the digest of the step's inputs.
`RELEASE_INPUTS` lists `scripts/check-build.sh` itself among them. So every edit of the script,
a comment included, misses the stamp. The next local run then builds `imedge`, `imedge-hub`,
`imedge-shadow-compare`, and the hub with its feature `mysql` for both musl targets.

The review of ticket 05 of `docs/plan/backlog-defects-hygiene/` measured the cost: two runs of
`scripts/check-all.sh` after edits of the script took 1229 s and 1371 s, about 10 to 15 minutes
more than a run that skipped the step. CI builds the release binaries on every run anyway.

**Where.** `scripts/check-build.sh` (`RELEASE_INPUTS`, `release_digest`, `static_release`).

**Next.** Have the digest cover only what the step runs, such as the step's own functions and
the lists it reads, or move the step into a script of its own that the inputs name, with a
self-test case that an edit elsewhere in the build check keeps the stamp.
