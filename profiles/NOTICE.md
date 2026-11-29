# Sources of the device profiles

The device profiles in this directory are written from public sources each names: the MIBs, the
IANA registry of enterprise numbers, vendor documentation, and the BSD-licensed SNMP profiles of
Datadog's integrations-core. One part rests on running the PHP node:

Mirrors im-edge/snmp-feature@e264775: the scenarios of `generic.toml`, which
every other profile runs as well: the nine scenarios the scheduler of the PHP node runs on every
target, as the PHP node showed them on the recorded walks of
`crates/imedge-domain/tests/golden/walks/`.

The repositories of im-edge these files rest on are under the MIT License; their copyright notice
and licence text stand in [`THIRD-PARTY-NOTICES.md`](../THIRD-PARTY-NOTICES.md).
