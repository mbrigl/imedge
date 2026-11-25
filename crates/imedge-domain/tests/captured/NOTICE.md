# Captured walks

Walks of real SNMP agents, captured and anonymised with `tools/walks/walks.py`, and the golden
files `<walk>.records` that the test `tests/captured.rs` writes from them.

- `devcontainer-snmpd.snmprec`: the net-snmp agent 5.9.4 (Debian 13 package `snmpd`
  5.9.4+dfsg-2+deb13u1) of this repository's Dev Container, with the bgpd of FRR 10.3 (Debian
  package `frr` 10.3-3+deb13u1) attached over AgentX, as `tools/walks/lab.sh` starts them;
  captured on 2026-11-25 with a read-only community of the full view, and curated by the
  capture's options to the lab and away from the container:
  `--keep-processes snmpd,bgpd`, `--drop-mounts` of the container's bind mounts and masked paths
  (`/workspaces`, `/run/`, `/home`, `/root`, `/tmp`, `/vscode`, `/etc/`, `/proc/`, `/sys/`),
  `--keep-installed 5`, `--neutral-kernel`, `--replace-text` for the processor's model and two
  vendor names of hardware sensors, and `--exclude 1.3.6.1.4.1.8072.1.2` (net-snmp's table of
  its registered modules). The walks `../routing/frr-captured-a.snmprec` and `-b` are the system
  group and the BGP subtrees of the lab's two agents, taken the same day with the same map.

The anonymisation's report named no leak. Before they were committed, the walks were read line by
line for anything of the host or its user: its host name, addresses, MAC addresses, user name,
paths, kernel, and hardware. What they still hold of the host: its interface names, the number of
its processors, its disks and hardware sensors as lm_sensors names them, and the uptime and
counters; net-snmp's engine id keeps its enterprise and format, and its data is a counter. No
upstream file is copied, so no licence beyond this repository's applies.
