# Ticket: The edge node installs on the common distributions

## What to build

The maintainer decided on 2026-11-29 that the edge node runs on the common Linux distributions,
not only on RHEL and its rebuilds; what rests on the PHP node, the switch from it, the rollback to
it, and the comparison of the two, stays on RHEL, Alma Linux, and Rocky Linux 8 and 9, where the
PHP node's packages exist. The specification's constraint names the distributions: RHEL, Alma
Linux, and Rocky Linux 8 and 9, Debian 12, Ubuntu 22.04 and 24.04, and SUSE Linux Enterprise and
openSUSE Leap 15, with systemd, on x86_64 and aarch64.

The binaries are static (SEC-no-system-libraries), so the program itself does not differ between
them. What differs is the installation: the README's section "Installing the node" uses `dnf`,
`useradd` of RHEL, and the unit and tmpfiles paths of the PHP package. It gains, for a new host
without a PHP node, an installation that works on each named distribution: rrdtool and rrdcached
from the distribution's packages (`dnf`, `apt`, `zypper`, with their package names), the service
user, the unit and the tmpfiles entry at paths every named distribution reads, and how ICMP gets
its permission where `net.ipv4.ping_group_range` differs (ARCHITECTURE, the ICMP collector). The
switch from a PHP node and the rollback stay as they are and say that they are for RHEL, Alma
Linux, and Rocky Linux alone. Where the unit or the tmpfiles entry assumes a path or a group that
one of the distributions lacks, it is made to work on all of them.

A check decides it: CI starts a container of each named distribution (one image per family is
enough where versions do not differ in what the installation uses), runs the installation of the
README there with the release binary, and checks that the unit and tmpfiles entry are valid
(`systemd-analyze verify`, `systemd-tmpfiles --dry-run` or `--create` where the image allows), that
`imedge --version` runs, and that `imedge init` writes its configuration as the service user. SUSE
Linux Enterprise is covered by openSUSE Leap, RHEL by Rocky Linux or Alma Linux, where no free image
of the original exists.

## Acceptance criteria

- [ ] Given the README's installation for a new host, when it runs in a container of Debian 12,
      Ubuntu 22.04 and 24.04, openSUSE Leap 15, and Rocky Linux or Alma Linux 8 and 9, then it
      succeeds, `systemd-analyze verify` accepts the unit, the tmpfiles entry is accepted, and
      `imedge --version` and `imedge init` as the service user succeed; a CI job runs it on each
      change of the installation, the unit, the tmpfiles entry, or the release build.
- [ ] Given the README, when an operator reads the switch and the rollback, then they say that both
      run on RHEL, Alma Linux, and Rocky Linux 8 and 9 alone, and why.
- [ ] Given the tree, when `scripts/check-all.sh` runs, then it passes and no test is weakened.

## Read first

- Touches: `README.md`, `packaging/imedge.service`, `packaging/imedge.tmpfiles`,
  `.github/workflows/checks.yml`, `docs/ARCHITECTURE.md`, `crates/imedge-node/tests/packaging.rs`
- `docs/SPECIFICATION.md`: Constraints, the platforms.
- SEC-no-system-libraries and OPS-actions-by-major-tag, *Decision*.
- `scripts/check-build.sh`, the release build the CI job uses.

## Blocked by

- None (can start immediately)

## Mode

unattended: the CI job decides it, and one revert undoes it. It touches no peer link and no
credential. Stop and hand off when a named distribution cannot run the node's unit without a change
of the program, or when the CI runner cannot start containers of a named distribution.
