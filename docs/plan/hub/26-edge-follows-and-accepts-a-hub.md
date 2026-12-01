# Ticket: The edge node changes its followed hub and records the acceptance of the Rust hub

## What to build

An operator changes the hub an edge node follows with one command on the edge host, and records
the acceptance of the Rust hub with another. The runbook of the switch in
`docs/plan/hub/22-switch-and-rollback-of-the-hub.md` runs both on every edge host, since the hub's
commands do not reach an edge host (API-hub-node-protocol §12).

The edge's program gains two commands:

- `imedge hub follow <hub-uuid>` names the followed hub in the node configuration, and the node
  takes it into effect without losing a stream entry. The node then applies the assignment of the
  hub it follows and refuses a call of the other hub that changes a metric store or sends a
  credential. Before it names the PHP hub, the command compares the node's oldest kept position with
  the position the PHP hub stored. It refuses, naming both positions, when an entry above the PHP
  hub's position is gone (API-hub-node-protocol §12).
- `imedge hub accept` records the acceptance in the node configuration. It refuses while the
  followed hub is the PHP hub. The node then leaves out the PHP-hub adapter, its peer link to the
  PHP hub, and the PHP hub's floor (API-hub-node-protocol §13).

The setting of the followed hub, its default, and the retention it drives are
`docs/plan/hub/04-change-streams-over-the-hub-link.md`. This ticket adds only the two commands. The
shadow operation of `docs/plan/hub/21-shadow-operation-of-the-hubs.md` builds on them.

## Acceptance criteria

- [ ] Given an edge node linked to a PHP hub and a Rust hub that follows the PHP hub, when
      `imedge hub follow` names the Rust hub, then the node applies the Rust hub's assignment and
      loses no stream entry.
- [ ] Given an edge node that follows the Rust hub, when `imedge hub follow` names the PHP hub, then
      the node applies the PHP hub's assignment again, refuses the Rust hub's calls that send a
      credential or change a metric store, and loses no stream entry.
- [ ] Given an edge node from which an entry above the PHP hub's stored position is gone, when
      `imedge hub follow` names the PHP hub, then it refuses, names the node's oldest kept position
      and the PHP hub's position, and changes nothing.
- [ ] Given an edge node that follows the PHP hub, when `imedge hub accept` runs, then it refuses
      and changes nothing.
- [ ] Given an edge node that follows the Rust hub, when `imedge hub accept` runs, then the node
      records the acceptance and leaves out the PHP-hub adapter, its peer link to the PHP hub, and
      the PHP hub's floor.

## Read first

- Touches: `crates/imedge-node/src/main.rs`, `crates/imedge-node/src/config.rs`,
  `crates/imedge-node/src/composition.rs`, `crates/imedge-adapter-hub-link/`,
  `crates/imedge-adapter-store/`, `crates/imedge-node/tests/`, `README.md`
- API-hub-node-protocol §7, §12, §13, OPS-edges-switch-one-by-one.
- Glossary: **Followed hub**, **Stream position**, **Shadow operation**, **Hub link**.
- The golden path: the command `imedge migrate-php` in `crates/imedge-node/src/migrate_php.rs` and
  its tests; the hub link of `docs/plan/hub/03-hub-link-registers-an-edge-node.md`.
- The seam: the edge's program as a process with a PHP hub and a Rust hub of tests, as the
  integration tests of API-hub-node-protocol run a hub and an edge node over TCP.

## Blocked by

- docs/plan/hub/09-calls-to-edge-nodes-and-rest-measurements.md
- docs/plan/hub/20-import-a-php-hub-into-sqlite.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md):

- Tests decide every criterion, inside the Dev Container.
- The scope is two commands of the edge's program and what they write; a wrong result costs
  one revert of the ticket's commits on the `feat/` branch, since no real edge host changes.
- It touches the hub link and the node configuration, which that ADR's clause 8 lets run
  unattended; the review checks it against the threats of the specification. It decides no ADR and
  changes no specification (clause 12).
- It runs alone, one ticket at a time on the `feat/` branch (clause 13): it shares the edge's
  composition crate and the hub link's crates with the tickets around it.
- A wrong result shows as a lost stream entry, an assignment of the wrong hub applied, or a command
  that changes a node it must refuse. The criteria prove it right.
- Stop when a command needs a change of API-hub-node-protocol, or when `scripts/check-all.sh` stays
  red three times for the same cause; then leave the state here and hand off.
