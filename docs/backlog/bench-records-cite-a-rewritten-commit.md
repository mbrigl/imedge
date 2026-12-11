# The recorded hub run in the bench tests cites a commit no branch holds

**Observed.** The comment above `RECORDED_BOOT` in `bench/test_analysis.py` names the Rust hub
of the recorded window of 2026-12-01 by the SHA of the commit it was built from. A rebase rewrote
that commit before ticket 05 of the hub merged; no branch holds it, and git drops it once no
reflog keeps it. Its subject is "fix(bench): each change source links from a loopback address of
its own", folded into the commit of ticket 05 of the hub on `main`. The check of cited commits of
ticket 03 of the revision of 2026-12-10 reads Markdown under `docs/` only, so it does not see the
comment. The same SHA stands in the evidence of `RECORDED_HUB`, as the run wrote it.

**Where.** `bench/test_analysis.py`, the comment before `RECORDED_BOOT`.

**Next.** Cite the commit in the comment by its subject or by the commit of `main` that holds
it, and keep the evidence as recorded.
