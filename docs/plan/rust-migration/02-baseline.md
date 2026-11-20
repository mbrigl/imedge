# Ticket: Measure the baseline of the PHP node

## What to build

An operator can reproduce the performance figures of the PHP node with one command, so that Q-1 has
numbers to compare against. A simulator replays recorded walks; MariaDB, rrdcached, Redis, and the
PHP node run inside the Dev Container. A load generator raises the number of targets until
saturation. Every figure of Q-1 is measured, with the resource that limits it at saturation.

## Acceptance criteria

- [ ] Given the recorded walks, when the benchmark command runs, then it reports every figure that
      Q-1 lists.
- [ ] Given two runs on the same hardware, when their figures are compared, then each differs by at
      most 10 percent.
- [ ] Given saturation, when the report is read, then it names for each figure whether CPU, disk,
      network, or the simulator limited it.
- [ ] Given no recorded walk of a real device for a scenario, when the benchmark runs, then the
      report marks that scenario as simulated from sample data.

## Read first

- Touches: `bench/`, `scripts/`, `.devcontainer/`
- [OPS-rust-devcontainer-image](../../adr/OPS-rust-devcontainer-image.md).
- Q-1 of [`SPECIFICATION.md`](../../SPECIFICATION.md#quality-goals).
- Glossary: **Baseline**, **Recorded walk**.
- [`reference/de/zielarchitektur.md`](../../reference/de/zielarchitektur.md), section 8: the figures
  and the hot paths.

## Blocked by

- None (can start immediately)

## Mode

unattended: the PHP node, its services, and the simulator run inside the Dev Container, as
[OPS-rust-devcontainer-image](../../adr/OPS-rust-devcontainer-image.md) decides; the report names
the hardware. Stop when the PHP node fails to run in the container.

## Where it stands

The session of 2026-11-19 landed the benchmark (`scripts/bench-baseline.sh`, `bench/`). Criterion 2
is still open after the runs of 2026-11-19 and 2026-11-20.

- Criteria 1, 3, and 4 hold.
  - A run reports every figure of Q-1 with the resource that limited it.
  - A run marks each scenario as simulated from sample data.
  - `scripts/test-bench-baseline.sh` decides the derivation.
- Criterion 2 does not hold. Run4 and run5 had no other ticket session beside them, and only two
  of ten figures agreed within 10 percent: discovered addresses (0.2 percent) and memory per
  1,000 targets (1.4 percent).
  - The two runs did not see the same host. Run4 ran on kernel 7.3.3 on 2026-11-19, run5 on
    kernel 7.3.4 on 2026-11-20, after the host restarted.
  - The report counted 1.3 cores outside the benchmark for run4 and 3.0 cores for run5. That
    count is not a measure of foreign load. It grows with the target count while no other
    session runs. It most likely includes the kernel's loopback UDP processing, which /proc
    charges to no process.
- Some figures are unstable by construction:
  - Polled targets per second depends on whether a step lands past the collapse point near
    8,000 targets. Run4 sustained 8,000 targets, run5 collapsed there.
  - Stored measurements per second depends on whether the step of 2,000 targets creates 95
    percent of its RRD files within the warm-up.
- The session of 2026-11-20 changed the harness on the maintainer's choice, and reworked it after
  a review. No run has measured with it yet.
  - One command makes two runs back to back and compares them. Each report records the kernel
    and the boot ID. The comparison decides criterion 2 only for quiet runs of one boot. A
    comparison across boots is refused unless `--across-boots` is given, and then it does not
    decide.
  - Before a step, a warm-up lets the node create the RRD files of its new targets. A step counts
    for stored measurements only when every one of its targets has as many files as a complete
    target, counted in the metric store's Redis.
  - Both capacities come from one search: the fixed steps (250 to 2,000 targets), then steps a
    factor of 1.25 apart, then a bisection down to 3 percent, with a restart of the node after a
    step that collapsed it. Each capacity is the value at the highest sustained step, limited by
    the step above it.
  - The foreign load sums the CPU of processes outside the benchmark's process tree.
  - The first failed load of each bracket is measured twice before it counts. A stored
    capacity that polling cut short is marked as a lower bound. A restart that loses RRD files
    or their mapping aborts the run, and the report of an aborted run keeps its steps.
  - The maintainer decided that the later measurement of the Rust node uses the same retest
    rule, so that its capacities carry the same upward bias.
- Next: two runs in a quiet window, `scripts/bench-baseline.sh`, about 3–4 hours, with a peak
  of up to about 880 GiB on the file system of `/var/tmp`.
