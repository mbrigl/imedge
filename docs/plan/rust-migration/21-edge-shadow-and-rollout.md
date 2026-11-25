# Ticket: Compare a Rust edge node with a PHP edge node and switch edge nodes one at a time

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

An operator runs a PHP edge node and a Rust edge node side by side against the same PHP hub and
receives a daily comparison, then switches edge nodes one at a time and can take each back. A
comparison command reads, for the targets of both nodes, the rows the PHP hub wrote into its MySQL
database and the two sets of RRD files over a period, with a configurable tolerance, and reports
differences grouped by target, table, and column as Markdown and JSON. The migration command
switches one edge node: it imports the node's configuration and certificate, reuses its RRD files
and brings their PHP UUIDs into the metric store's inventory, so that the node does not report them
to the hub a second time (ticket 31), and starts its change stream above the last position the hub
stored for it, or starts a full comparison by checksums. A rollback script restores the PHP node of
that host with its data. A runbook in the README covers the shadow operation, the switch, its
checks, and the rollback. Everything is tested inside the Dev Container against a PHP hub with
MariaDB, as the baseline ticket sets them up.

## Acceptance criteria

- [ ] Given test data with planted differences, when the comparison runs, then it reports each of
      them.
- [ ] Given a PHP hub and two PHP edge nodes, when the runbook switches one edge node, then it runs
      the Rust node, the other keeps running PHP, and the hub's database and the RRD files show no
      loss compared with before.
- [ ] Given a switched edge node, when the rollback script runs, then its PHP node runs again with
      its data, and the PHP hub and its database are untouched.
- [ ] Given web-grapher, when it shows a graph of a Rust node, then it renders; screenshots are
      attached.
- [ ] Given the shadow operation, when Icinga Web 2 at the hub and on the edge node opens the node
      views of the Rust node, then they show it; screenshots are attached. This criterion moved
      here from the node methods ticket by the maintainer's decision of 2026-11-24.
- [ ] Given Icinga Web 2 beside the PHP hub, when its discovery views are used on a Rust node,
      then they start, list, follow, stop, and delete a discovery job; screenshots are attached.
      This criterion moved here from the ticket of discovery and the snmp methods, whose Dev
      Container holds no Icinga Web 2 (the dispatcher's decision of 2026-11-25).
- [ ] Given the runbook, when it is followed in the Dev Container, then the shadow operation runs
      without a question back.

## Read first

- Touches: `crates/imedge-compare/`, `crates/imedge-node/`, `packaging/`, `README.md`
- [OPS-edges-switch-one-by-one](../../adr/OPS-edges-switch-one-by-one.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [SEC-mtls-node-identity-roles](../../adr/SEC-mtls-node-identity-roles.md).
- Glossary: **Shadow operation**, **Mixed operation**.

## Blocked by

- docs/plan/rust-migration/12-discovery-and-snmp-methods.md
- docs/plan/rust-migration/13-metric-store.md
- docs/plan/rust-migration/30-edge-visible-at-the-php-hub.md
- docs/plan/rust-migration/31-rrd-files-in-the-change-stream.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md): it
builds the tools, the command, the rollback, and the runbook. Running the shadow operation and
switching real nodes is the operator's work after the run.
