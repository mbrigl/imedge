# The case of the hooks pin check for a '#' inside a string passes without the rule it names

**Observed.** The case "a '#' inside a string starts no comment" of
`scripts/fixtures/check-hooks.txt`, moved unchanged from the inline self-test, writes
`rules = [<rules>, "docs/x#y"] # a comment`. A copy of `scripts/check-hooks.sh` whose reader of
`nuc.toml` takes every `#` for the start of a comment, inside a string or not, still passes it: the
cut leaves every hook/ rule in its quotes before the `#`, so nothing the case asserts changes. The
hand-mutation of ticket 01 of the revision of 2026-11-18 found it; the inline case of the self-test
before the move let the same mutant pass. A `#` inside a string before a hook/ rule, such as
`rules = ["docs/x#y", <rules>]`, would tell the two readers apart. The same mutation pass found
that no case writes the blob list with CRLF line endings, which the reader strips.

**Where.** `scripts/fixtures/check-hooks.txt`, the case of the `#` inside a string;
`scripts/check-hooks.sh`, the awk reader of `nuc.toml` and the loop over `.githooks/nuc.blobs`.
