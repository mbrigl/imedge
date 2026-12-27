# The releases of Icinga Web 2 are pinned twice, and nothing holds them equal

**Observed.** `bench/icingaweb2.sh` pins five releases by URL and SHA-256: Icinga Web 2, the
Icinga PHP library, its third-party libraries, the incubator module, and the IMEdge module.
`lab/icingaweb2/Containerfile` copies the same five pairs by hand, and its header, `lab/README.md`,
and `docs/ARCHITECTURE.md` say the lab takes the releases of `bench/icingaweb2.sh`. They agree on
2026-12-27, yet no check compares them, so an update of one leaves the other behind. In the same
way `lab/imedge/Containerfile` repeats by hand the packages and the PECL build of `ev` of
`bench/setup.sh`, while it reads the PHP commits from `bench/php-node.json` and cannot drift from
those. The audit of the project's scripts found it on 2026-12-27.

**Where.** `bench/icingaweb2.sh` (the array `releases`), `lab/icingaweb2/Containerfile` (the
`ARG` lines), `bench/setup.sh`, and `lab/imedge/Containerfile`.

**What decides it.** The maintainer chooses one:

- one file holds the pins, such as a list under `bench/`, which both read, as the lab reads
  `bench/php-node.json`;
- a check of the project's own compares the two and is declared by a `[[check]]` table;
- the copy stays, and the headers say that an update changes both.
