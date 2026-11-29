# Cases of the compatibility contract

Mirrors im-edge/node@65f829b: the JSON-RPC requests and responses of the
node's local socket.
Mirrors im-edge/snmp-feature@e264775: the requests and responses of the
`snmp.*` methods; for `snmp.getScenarioDefinitions` only the structure of a scenario definition,
written by hand.
Mirrors im-edge/metrics-feature@46e7280: the requests and responses of the
`metrics.*`, `metricStore.*`, and `rrd.*` methods.
Mirrors im-edge/inventory-feature@5701d2b: the requests and responses of the
`inventory.*` methods.

The responses were recorded on 2026-11-21 at a PHP node of these commits in the fixture that
`../php-node.py` sets up, by `imedge-contract record`. A recording keeps what the comparison reads:
the first entry of a list of any length, the start of an error message that a `prefix` rule names, a
message without PHP's source locations. The responses of `snmp.getScenarioDefinitions` and
`node.getAvailableMethods` are no recordings: they are structures in own words (`handWritten`),
which a recording keeps, since the node sends there the definitions of `data/scenarios.json` of
`snmp-feature` and the doc comments of its PHP code. The requests take the forms the call sites of
`icingaweb2-module-imedge` at `30a3efb` and `web-grapher` at `6395269` send, as `methods.json` names
them. No upstream file and no part of one is copied.

`peer-link.json` holds the messages of a peer link between a PHP hub and a PHP edge node of these
commits, recorded on 2026-11-22 by the relay of `../php-mesh.py --record`:
Mirrors im-edge/node@65f829b: the routing messages of a peer link and the
answers of `node.getName`, `node.getAvailableMethods`, and `node.streamDbChanges`.
Mirrors im-edge/inventory-feature@5701d2b: the hub's calls to a node, their
order, and their parameters.
Mirrors im-edge/snmp-feature@e264775: the forms of the credentials and targets
of `snmp.setCredentials` and `snmp.setKnownTargets`, with the invented credentials of the fixture.
The recording keeps the names of the node's methods without their descriptions and the first entry
of a change stream answer, and puts variables where a value belongs to one run.

`peer-link-refused-credential.json` holds the hub's credentials of that fixture with one the node
cannot use, and the PHP edge node's answers to them, observed on 2026-11-26 in the Dev Container
and written by hand without PHP's source locations:
Mirrors im-edge/snmp-feature@e264775: the answers of `snmp.setCredentials`
and `snmp.setKnownTargets` to an SNMPv3 credential with a pass phrase under 8 characters.
Mirrors im-edge/inventory-feature@5701d2b: the hub sends `snmp.setKnownTargets`
only after an `snmp.setCredentials` that succeeded.

The repositories of im-edge these files rest on are under the MIT License; their copyright notice
and licence text stand in [`THIRD-PARTY-NOTICES.md`](../../../THIRD-PARTY-NOTICES.md).
