# Ticket: Draft the open decisions as proposed ADRs or specification changes

## What to build

Several decisions are open that later tickets depend on. The session interrogates the human on each
and drafts the outcome: a proposed ADR by the `propose-adr` skill, or a change of the
specification for the human to land. Nothing is decided by the session.

The open questions:

1. Licence of the PHP repositories and the relation to the upstream project: rewrite, fork, or
   contribution. The analysis found no licence file in `node`, `snmp-feature`, `metrics-feature`,
   and `inventory-feature`.
2. Scale: targets per edge node, edge nodes per hub, changes per second, offline time to buffer.
   The answer moves into the Assumptions and Q-1 of the specification.
3. FIPS-validated cryptography.
4. High availability of the hub.
5. Databases: MySQL and MariaDB versions, PostgreSQL or not.
6. Duration of the mixed operation, and whether Icinga Web 2 stays a client.
7. Receiving SNMP traps and informs.
8. Minimum supported Rust version.
9. Authentication of the REST interface.
10. Order of further collection techniques.

## Acceptance criteria

- [ ] Given each of the ten questions, when the session ends, then a proposed ADR or a drafted
      change of the specification exists for it, or the human deferred it in writing.
- [ ] Given the licence question, when it is drafted, then it lists per PHP repository the licence
      found and the artefacts the Rust code would take over.
- [ ] Given the drafts, when `scripts/check-all.sh` runs, then the documentation checks pass.

## Read first

- Touches: `docs/adr/`, `docs/SPECIFICATION.md`, `docs/adr/README.md`
- The skill `propose-adr` and its catalogue.
- [`reference/de/zielarchitektur.md`](../../reference/de/zielarchitektur.md), section 2: the open
  decisions as analysed.

## Blocked by

- None (can start immediately)

## Mode

with the human: it takes or prepares decisions only the human makes.
