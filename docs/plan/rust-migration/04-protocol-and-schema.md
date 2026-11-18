# Ticket: Describe the mesh protocol and freeze the central schema

## What to build

A developer without PHP knowledge can implement a peer that talks to PHP nodes, and knows the
exact central schema the hub writes. The session derives from the PHP repositories at the analysed
commits the netstring framing, the JSON-RPC forms, the routing messages, the connection set-up, the
peer types, and the fields of change stream entries. It takes the MySQL schema with all migrations
up to the one that adds tenants as a reference, and lists the scenario destination tables missing
from it with an assessment whether those scenarios are active. Recorded messages become test data.
What has to last moves into the architecture overview and the glossary.

## Acceptance criteria

- [ ] Given the description, when a test client built from it alone connects to a PHP node, then it
      exchanges a remote procedure call (checked again in the mesh ticket).
- [ ] Given the reference schema, when it is compared with the analysed commit of
      `inventory-feature`, then it is identical and names its origin.
- [ ] Given each scenario of `scenarios.json`, when the list of missing tables is read, then every
      destination table absent from the schema is named with an assessment.

## Read first

- Touches: `schema/`, `crates/imedge-adapter-mesh/tests/data/`, `docs/ARCHITECTURE.md`,
  `docs/GLOSSARY.md`
- [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md).
- Glossary: **Peer link**, **Change stream**.
- [`reference/README.md`](../../reference/README.md): the analysed commits.

## Blocked by

- None (can start immediately)

## Mode

with the human: it touches the compatibility contract, which
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md) keeps with the human.
