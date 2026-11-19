# Ticket: Describe the mesh protocol and the central schema

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

A developer without PHP knowledge can implement a peer that talks to PHP nodes, and knows the
central schema the hub has to import. The session derives from the PHP repositories at the analysed
commits the netstring framing, the JSON-RPC forms, the routing messages, the connection set-up, the
peer types, and the fields of change stream entries. It describes the MySQL schema with all
migrations up to the one that adds tenants: in step 1 it names the tables and columns a change
stream entry must use so that the PHP hub writes it, and in step 2 it is the source of the
import. It lists the scenario
destination tables missing from it with an assessment whether those scenarios are active. Recorded
messages become test data. What has to last moves into the architecture overview and the glossary.

## Acceptance criteria

- [ ] Given the description, when a test client built from it alone connects to a PHP node, then it
      exchanges a remote procedure call (checked again in the mesh ticket).
- [ ] Given the schema description, when it is compared with the analysed commit of
      `inventory-feature`, then it names every table and column and its origin.
- [ ] Given each scenario of `scenarios.json`, when the list of missing tables is read, then every
      destination table absent from the schema is named with an assessment.

## Read first

- Touches: `schema/`, `crates/imedge-adapter-mesh/tests/data/`, `docs/ARCHITECTURE.md`,
  `docs/GLOSSARY.md`
- [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md),
  [DAT-central-store-own-schema](../../adr/DAT-central-store-own-schema.md).
- Glossary: **Peer link**, **Change stream**.
- [`reference/README.md`](../../reference/README.md): the analysed commits.

## Blocked by

- None (can start immediately)

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md). Stop
before a file of the PHP repositories is copied while the licence is unsettled; describing the
protocol and the schema in own words is allowed and carries the marker of `docs/CONVENTIONS.md`.
