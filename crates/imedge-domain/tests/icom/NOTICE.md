# Walk of an Icom base station

`icom-wmac.snmprec` is a synthetic walk of an Icom wireless MAC base station with two terminal
stations, one connected and one not, and two sensors. Icom's vendor MIB is not public, so the walk
is written from the object identifiers and indexes the PHP node's scenario classes read:

Derived from im-edge/snmp-feature@e264775: the object identifiers, the index, and the meaning of
the values of `PollIcomBsTsConfig`, `PollIcomBsTsStatus`, and `PollIcomSensors` and their entries
in `data/scenarios.json`. The values themselves are invented; no upstream file is copied.

`snmp-feature` is under the MIT License; its copyright notice and licence text stand in
[`THIRD-PARTY-NOTICES.md`](../../../../THIRD-PARTY-NOTICES.md).
