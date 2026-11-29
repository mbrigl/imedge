# Measurements and slots of the PHP node

Mirrors im-edge/snmp-feature@e264775: `*.measurements.json` hold the
measurements the PHP node took from the recorded walks under `walks/`, captured by
`bench/golden.py` with the commits each file names: the metric, the instance, the tags, and the
name, type, and value of each data source. `*.on-request.measurements.json` hold those the PHP
node took from the scenarios it ran on request (`snmp.scenario`, `bench/golden.py --on-request`),
which the file names. No upstream file is copied.

The recorded walks under `walks/` are synthetic devices written from the public MIBs; they rest on
no upstream file.

`scheduler.slots.json` holds the slots the PHP scheduler's own classes give 1,500 targets and the
slot each scenario runs at given times, captured by `bench/scheduler_golden.php` with the commit
the file names. No upstream file is copied.

The repositories of im-edge these files rest on are under the MIT License; their copyright notice
and licence text stand in [`THIRD-PARTY-NOTICES.md`](../../../../THIRD-PARTY-NOTICES.md).
