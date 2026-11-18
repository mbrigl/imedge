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
