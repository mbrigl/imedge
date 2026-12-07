# Ticket: The specification states what the MySQL mode carries and how it ends

## What to build

A drafted change of `docs/SPECIFICATION.md`, which the maintainer decides
([NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md)). Nothing of it lands without
the maintainer.

The MySQL mode of the hub was the largest driver of complexity in the hub plan:

- every finding of ticket 21, the shadow operation, had a variant per mode, and its reviews found
  a guard "dead in production … in MySQL mode";
- the inventory repository grew a second read for the mode, `every_nodes_records` beside
  `inventory_records`, which the MySQL adapter refuses (ticket 17, lesser finding 6);
- the MySQL mode has a race of REPEATABLE READ that SQLite mode does not have (ticket 17);
- the build script builds and tests the hub twice (DAT-hub-optionally-on-php-mysql,
  *Consequences*), part of the cost ticket 05 of this revision names;
- the hub in MySQL mode has no Icinga ingest, no forwarding of traps, and no backup of its state
  directory, and no ADR or ticket says whether it gets them (the deleted backlog entry
  `mysql-mode-without-icinga-ingest-traps-and-backup`, which this ticket replaced).

The specification says today, under *Constraints*, that the move of the Icinga Web 2 module to the
hub's REST interface is a later plan, not part of step 2.
[DAT-hub-optionally-on-php-mysql](../../adr/DAT-hub-optionally-on-php-mysql.md) names "the end of
the MySQL mode once the Icinga Web 2 module uses the generic interface" as a follow-up. No document
says when or how it ends.

Three criteria no longer say what the work built:

- **G-10** asks that an edge node forward each trap through the hub to the Icinga API. A hub in
  MySQL mode forwards none.
- **Q-5** holds the compatibility contract "until the hub has switched in step 2". After the
  switch in MySQL mode, the hub's local socket serves Icinga Web 2, and its tests run the contract
  suite against it with the deviations of its ticket.
- **G-4** holds both modes to the same inventory records, targets, and tenants. The comparison of
  ticket 21 lists known differences, such as the PHP hub's own Icinga RRD files, that the
  criterion does not name.

The draft for the maintainer, to be put in words with them:

1. *Constraints*: the MySQL mode serves installations with today's Icinga Web 2 until the module
   uses REST. It ends then: the hub imports its database into SQLite once, and a later release
   drops the feature. The plan of the module's move names the release.
2. *Constraints* or *Out of scope*: what a hub in MySQL mode carries of G-10, the Icinga ingest,
   and the backup, or that it carries none of them.
3. G-10 names the mode it holds in, after point 2.
4. Q-5 holds the contract on the hub's local socket in MySQL mode for as long as the mode exists,
   with the deviations its tests record.
5. G-4 names the known differences of the comparison as exceptions with their reasons, or the
   maintainer decides that the comparison must report none.

The accepted ADRs the change would move: DAT-hub-optionally-on-php-mysql (its follow-up becomes a
decision of the date or the condition of the end), API-mysql-hub-serves-local-socket (how long the
hub serves the local socket), and
[API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md) (REST stays off
in MySQL mode).
Each moves by a superseding ADR, which the maintainer accepts.

## Acceptance criteria

- [ ] Given the draft, when the maintainer has decided each of the five points, then the
      specification states them, and each accepted ADR that a decision moves has a proposed ADR
      that supersedes it.
- [ ] Given the changed G-10, Q-5, and G-4, when the tests that cite them are read, then each test
      decides what its criterion now says, or a ticket names the test to change.

## Read first

- Touches: `docs/SPECIFICATION.md`, `docs/GLOSSARY.md` (where a term changes), the proposed ADRs
  the decisions call for
- `docs/SPECIFICATION.md`: G-4, G-10, Q-5, and *Constraints*.
- [DAT-hub-optionally-on-php-mysql](../../adr/DAT-hub-optionally-on-php-mysql.md),
  [API-mysql-hub-serves-local-socket](../../adr/API-mysql-hub-serves-local-socket.md), and
  [API-versioned-rest-management §26](../../adr/API-versioned-rest-management.md).
- The README's runbooks of the shadow operation and the switch of the hub in MySQL mode.

## Blocked by

- None (can start immediately)

## Mode

with the human: the specification and the ADRs are the maintainer's to decide.
