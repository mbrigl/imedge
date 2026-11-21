# Ticket: Describe the central schema

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

A developer without PHP knowledge knows the central schema of the PHP hub: the tables and columns
the SNMP scenarios write to, and the source the hub of step 2 imports from. The session describes
the MySQL schema of `inventory-feature` at the analysed commit with all migrations up to the one
that adds tenants. In step 1 it names the tables and columns a change stream entry must use so that
the PHP hub writes it; in step 2 it is the source of the import. It lists the scenario destination
tables missing from it with an assessment whether those scenarios are active. What has to last
moves into the architecture overview and the glossary.

The description of the mesh protocol went to the mesh protocol ticket, which follows the tickets
free of PHP-hub compatibility, by the maintainer's decision of 2026-11-21.

## Acceptance criteria

- [ ] Given the schema description, when it is compared with the analysed commit of
      `inventory-feature`, then it names every table and column and its origin.
- [ ] Given each scenario of `scenarios.json`, when the list of missing tables is read, then every
      destination table absent from the schema is named with an assessment.

## Read first

- Touches: `schema/`, `docs/ARCHITECTURE.md`, `docs/GLOSSARY.md`
- [DAT-central-store-own-schema](../../adr/DAT-central-store-own-schema.md),
  [DAT-hub-optionally-on-php-mysql](../../adr/DAT-hub-optionally-on-php-mysql.md).
- Glossary: **Change stream**.
- [`reference/README.md`](../../reference/README.md): the analysed commits.

## Blocked by

- None (can start immediately)

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md). Stop
before a file of the PHP repositories is copied while the licence is unsettled; describing the
schema in own words is allowed and carries the marker of `docs/CONVENTIONS.md`.
