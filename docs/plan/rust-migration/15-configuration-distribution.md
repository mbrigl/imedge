# Ticket: Distribute targets and credentials to the nodes that need them

## What to build

Step 2 of the migration: the hub, after every edge node runs Rust.

An operator assigns targets in the central database, and each edge node receives exactly its own
targets and credentials, protected in transit beyond mTLS and at rest on the node. The selection
follows the PHP behaviour with tenants. Distribution happens at connection and on change. Plain
text columns in the database stay until a decision moves them.

## Acceptance criteria

- [ ] Given two edge nodes and two tenants, when the hub distributes, then each node receives only
      its own targets and credentials.
- [ ] Given a credential on an edge node, when its state store file is searched for the secret, then
      it is not found in plain text.
- [ ] Given any distribution, when the logs of hub and node are searched for the secret, then it is
      not found.

## Read first

- Touches: `crates/imedge-adapter-sql/`, `crates/imedge-app/`, `crates/imedge-adapter-store/`
- [ARC-roles-by-composition](../../adr/ARC-roles-by-composition.md),
  [OPS-crates-chosen-per-port](../../adr/OPS-crates-chosen-per-port.md).
- Glossary: **Target**, **Credential**, **Tenant**.
- Q-4 of [`SPECIFICATION.md`](../../SPECIFICATION.md#quality-goals).

## Blocked by

- docs/plan/rust-migration/14-inventory-repository.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks credentials and tenant isolation against the threats of the specification.
