# The enrollment's second pass does not check write access again for a directory found present

**Observed.** Run as root, `imedge enroll` and the hub link commands `csr`, `certificate`, and
`trust --hub-link` walk the directories of their files twice. The first pass
(`missing_directories`) checks that the service user `imedge` can write to each directory that
exists, and notes those missing. The second pass (`open_at`) makes the missing ones and checks
again only those: it gives one away where it is root's and empty, and checks write access
otherwise. A directory the first pass found present is opened again without a check. A directory
swapped into that place between the passes then takes the files unchecked. The pass does not give
it away, so the service user gains no directory of root's. The renewal can fail later where
`imedge` cannot write there.

The review of ticket 03 of `docs/plan/backlog-defects-hygiene/` found this. It predates the
ticket, and the ticket left it.

**Where.** `crates/imedge-node/src/enrollment.rs` (`missing_directories`, `open_at`),
`crates/imedge-node/src/certificates.rs`, `SEC-tokens-name-node-until-switch`, Q-7.

**Next.** Have `open_at` check write access for every directory it opens where a service user is
given, not only for one the first pass found missing, with a test that swaps a directory in
between the passes through the walk's hook.
