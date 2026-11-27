# The benchmark's self-test prints the CPU, kernel, and boot of the host

**Observed.** `scripts/test-bench-baseline.sh` runs `bench/baseline.py`, which records the kernel
release (`platform.release()`) and the boot id of the machine it runs on. The report line that
`bench/analysis.py` builds, "Measured now on <CPU model>, … kernel <release>, boot <boot id>",
prints them, with the CPU model, into the self-test's output. `scripts/check-all.sh` shows that
output in full under `--verbose` and when the self-test fails, so the values of the host reach the
check-all output, which a reviewer is handed and a session may paste on. The review of ticket 05
of the design revision of 2026-11-26 found them in the logs of earlier reviews.
`scripts/check-host-values.sh` reads only tracked test data, so it does not see this output.

**Where.** `scripts/test-bench-baseline.sh`; `bench/analysis.py`, the hardware line of the report;
`bench/baseline.py`, where it records the kernel and the boot id.
