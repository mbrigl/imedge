# Ticket: Run discovery and every snmp method from Icinga Web 2

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

An operator starts a discovery from Icinga Web 2 on a Rust node and uses every SNMP view. Discovery
jobs scan address ranges with the generators and rate of today; results can be listed, followed,
stopped, and deleted. The remaining `snmp.*` methods of the contract go through the management port.
The node accepts `snmp.setCredentials` and `snmp.setKnownTargets` from the PHP hub, polls the
targets it receives, and keeps the credentials protected at rest. The PHP-hub adapter takes these
two calls and turns them into the use cases for credentials and targets, as
[ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md) decides.

Icinga Web 2 beside the PHP hub reaches the `snmp.*` methods of a Rust node through the hub once
`OVER_LINKS`, the allow-list the composition root serves over the peer links to the hub's role
(`serve_compat`), names them. The hub's `snmp.setCredentials` and `snmp.setKnownTargets` share that
namespace, and the PHP-hub adapter's `Methods` hold one `Namespace` per namespace: `serve_compat`
stops the start when the adapter holds `snmp` already. Ticket 11 met the same for
`node.streamDbChanges` with `Methods::offer_by_name`. A `snmp.*` method that changes the node's
state, such as a discovery job, needs the same decision as the methods of `HUBS_ONLY`.

Until this ticket, a target is named by a UUID the node derives from its address
(`Inventory::TARGET_NAMESPACE`), and `node.streamDbChanges` sends the hub no change of such a
target (ticket 11, decided by the dispatcher on 2026-11-25). Once the hub's targets arrive with
their UUIDs (`Inventory::new` and `ChangeStream::identifying`), the records the state store holds
under derived UUIDs are migrated to the hub's UUIDs or deleted, never shipped to the hub.

The node polls the targets of the hub by their device profiles (`profiles/`, ticket 26).
`plan_targets` plans each target: its profile, its scenarios, and its quirks. A target without a
plan, because it did not answer its identity or a probe, is planned again later. The quirks of
each plan reach the SNMP collector through `SnmpPollCollector::with_quirks`. The maintainer
decided on 2026-11-22:

- Vendor profiles are on by default, in mixed operation too. A switch in the node configuration
  limits a node to the scenarios the PHP node runs, those of the profile `generic`, for a node
  that has to match the PHP node, such as in the shadow comparison of the ticket of the edge
  shadow and rollout.
- The variant chosen for a target is pinned: a later plan keeps it, even where the probe answers
  otherwise, so that no existing RRD file switches between the 64-bit and the 32-bit traffic.
  The state store keeps the pinned variants across restarts; only a deliberate reset clears a
  target's. Until the state store holds them, they are pinned in memory.
- While the switch is set, it overrides a pinned variant, since the node then polls exactly what
  the PHP node polls, which yields no `if_traffic` where a device has only 32-bit counters. The
  pin stays stored and applies again once the switch is cleared.

Upstream defects that the contract suite records as error cases for `snmp.*` are fixed and
re-recorded as deliberate deviations, by the maintainer's decision of 2026-11-22: a case marks
its deviation with `deviation`, which says why and holds the PHP node's response. The positive
error codes 32602 and 32603 are no such defect: the node keeps sending them while PHP code reads
its answers (the maintainer, 2026-11-24). The maintainer
confirmed on 2026-11-22 that the production PHP hubs send credentials
to their edge nodes. The defect of the analysed commits with a schema-15 database
(`docs/backlog/php-hub-cannot-ship-credentials-of-schema-15.md`) is therefore a property of those
commits, and the test fixture keeps working around it.

## Acceptance criteria

- [ ] Given the compatibility suite, when every `snmp.*` case runs, then it passes.
- [ ] Given a /16 range against the simulator, when both nodes discover it at the same rate, then
      they find the same targets, and the Rust node reaches at least the baseline in addresses per
      second.
      The comparison uses the same harness rules and holds end-to-end latency as informative,
      by the maintainer's decision of 2026-11-21.
- [ ] Given Icinga Web 2, when the discovery views are used, then they work; screenshots are
      attached.
- [ ] Given a PHP hub with targets assigned to a Rust node, when the node connects, then it
      receives their credentials and targets and polls them.
- [ ] Given targets of the PHP hub of different device families, when the node polls them, then
      each runs the scenarios its plan selects, with the quirks of its profile.
- [ ] Given a target that does not answer when it is planned, when it answers later, then the
      node plans it and polls it.
- [ ] Given a node whose configuration sets the switch to the scenarios of the PHP node, when it
      polls targets of vendor profiles, then it polls only the scenarios of `generic`.
- [ ] Given a target whose variant was chosen, when it is planned again and its probe now answers
      otherwise, then it keeps the chosen variant; after a restart too, and until a reset clears
      it.
- [ ] Given credentials received from the PHP hub, when the node's state store file and logs are
      searched for a secret, then it is not found in plain text.
- [ ] Given an SNMPv3 target whose `snmp_context` records name contexts of VRFs, when the node
      polls it again, then it feeds those records into `SnmpPollCollector::with_contexts` and
      reads each context for the scenarios that ask every context. An SNMPv1 or SNMPv2c target
      reads its default context alone, by the maintainer's decision of 2026-11-22.
- [ ] Given a Junos target, whose routing instances a community names as `instance@community`,
      and a FortiGate, whose VDOMs a community suffix names, when the node plans them, then it
      learns the names of their instances and VDOMs from a source the ticket names, such as a
      table of the device or the configuration, and keeps them as contexts of the target.

## Read first

- Touches: `crates/imedge-domain/`, `crates/imedge-app/`, `crates/imedge-adapter-snmp/`,
  `crates/imedge-adapter-compat/`, `crates/imedge-adapter-php-hub/`
- [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [ARC-php-hub-rows-in-adapter](../../adr/ARC-php-hub-rows-in-adapter.md).
- Glossary: **Discovery**, **Discovery job**, **Credential**, **Device profile**, **Variant**,
  **Quirk**.
- Q-4 of [`SPECIFICATION.md`](../../SPECIFICATION.md#quality-goals).

## Blocked by

- docs/plan/rust-migration/11-state-store-and-stream.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the calls against the recorded contract.
