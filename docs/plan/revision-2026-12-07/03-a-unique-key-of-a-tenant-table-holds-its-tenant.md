# Ticket: A test fails on a unique key of a tenant's table that leaves out the tenant

## What to build

A unique key across tenants lets one tenant learn the names of another: a write answers 409 where
the name is taken elsewhere and 201 where it is free. Ticket 07 of the hub had that as its
must-fix, the global `UNIQUE(name)` of migration 0001; review 02 had already named it as a lesser
finding, and it was deferred. Migrations 0005 and 0006 made the names of credentials, lifecycles,
and environments unique per tenant, compared regardless of case. Migrations 0009 and 0010 did the
same for sites and discovery rules, once REST wrote them. The rule is that a name is unique among
the names of its tenant, not across the hub. No check holds a later migration to it.

A test of `imedge-adapter-sqlite` opens a database migrated to the latest version and reads each
table's columns and unique indexes through SQLite's own pragmas. It fails on a unique index or
constraint of a table with a column `tenant_uuid` that leaves that column out, unless a table in
the test names the index with its reason. Such a reason is a decision of the maintainer or an ADR,
or a key of a UUID. The index `nodes_name` of migration 0001 is the known case: it keeps the names
of nodes unique across the hub, regardless of case. The session finds the decision that covers it
or hands it to the maintainer, as *Mode* says.

A table bound to its tenant through a parent, such as a target's records, holds no `tenant_uuid`.
The session decides whether the test follows the parent, and says why in the hand-off.

## Acceptance criteria

- [ ] Given the schema at the latest migration, when the test runs, then it passes, and each
      exception it lists names its reason.
- [ ] Given a migration of a test that adds a table with `tenant_uuid` and a `UNIQUE (name)`,
      when the test runs against it, then it fails and names the table and the index.
- [ ] Given the test, when it is read, then it cites DAT-central-store-own-schema and
      API-versioned-rest-management with `Verifies:` where their clauses decide the isolation of
      tenants.

## Read first

- Touches: `crates/imedge-adapter-sqlite/tests/` (a new test),
  `crates/imedge-adapter-sqlite/src/migrations/` (read only)
- [API-versioned-rest-management §17](../../adr/API-versioned-rest-management.md), on the rules
  of references and of other tenants' objects.
- `docs/CONVENTIONS.md`: "A tenant test holds the default tenant and a gone owner".

## Blocked by

- None (can start immediately)

## Mode

unattended: the test decides each criterion; the change adds one test file, and a wrong result
costs one revert. It touches no path that OPS-claude-code-human-merges keeps with the human, and it
fits under the cap on open agent work of
[OPS-claude-code-human-merges §6](../../adr/OPS-claude-code-human-merges.md), one ticket while the
plan runs in sequence. Where the test finds a unique key on the current schema that no decision
covers, the session stops and hands that key to the maintainer instead of choosing a reason or a
migration.
