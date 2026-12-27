# The SNMP throughput test fails like a check, and no table declares it

**Observed.** The test `requests_per_second_reach_the_baseline` of
`crates/imedge-adapter-snmp/tests/throughput.rs` cites Q-1 and is ignored, so it runs on a human's
instruction only, with `--ignored`. It fails where fewer than 99 % of its requests are answered,
and, with `IMEDGE_SNMP_BASELINE_RPS` set, where the adapter's requests per second fall below the
baseline, so it decides like a check. No `[[check]]` table of `nuc.toml` runs it, and no ADR of
this project narrows NUC-checks-run-by-nuc §2 for it, as OPS-baseline-benchmark-on-instruction
does for the baseline benchmark. The review of that ADR's
implementation found it on 2026-12-27.

**Where.** `crates/imedge-adapter-snmp/tests/throughput.rs` (its header, the ignore marker, the
assertion on the share of answered requests, and the assertion on `IMEDGE_SNMP_BASELINE_RPS`).
The other ignored tests under `crates/` were not read for a threshold: `tests/icinga2.rs` of
`imedge-adapter-icinga`, for one, fails where `icinga2` is not installed.

**What decides it.** The maintainer chooses one:

- the test reports its figures and the baseline, and fails no longer on a threshold;
- a project ADR narrows NUC-checks-run-by-nuc §2 for it, or OPS-baseline-benchmark-on-instruction
  is superseded by one that names both;
- the reading that an ignored cargo test is a command of the README's Build, Test & Run section,
  which the review of the benchmark's first approach rejected for a script.
