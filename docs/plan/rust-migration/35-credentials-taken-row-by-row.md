# Ticket: Take the hub's credentials row by row, so one bad credential costs only its targets

## What to build

Step 1 of the migration: the edge node against the unchanged PHP hub.

`snmp.setCredentials` refuses the whole call when one row fails, so one credential the node
cannot use (a pass phrase under 8 characters, an empty user, an SNMPv3 user over 32 octets) stops
the node from taking any new credential the hub sends. The maintainer asked on 2026-11-26 for the
node to take every row it can and to report the rows it refused.

The node keeps every valid credential, leaves out each refused one, and the targets that name a
refused credential are not polled, as for a target without a credential. The answer and the log
name each refused credential by its UUID and the reason, never by a secret. What the PHP node
answers in this case is checked against the PHP node in the Dev Container and kept where it
matters to the hub.

## Acceptance criteria

- [ ] Given rows of which one has a pass phrase under 8 characters, when the hub sends them, then
      the node takes every other credential and polls their targets.
- [ ] Given a refused credential, when its targets are planned, then none of them is polled with
      another credential, and the log names the credential's UUID and the reason once per call.
- [ ] Given a refused credential, when the answer or the log is read, then it holds no secret.
- [ ] Given the PHP node in the Dev Container and the same rows, when both answer, then the
      hand-off says how the PHP node answers, and the Rust node's answer does not make the hub
      stop sending (the contract suite holds a case for it).
- [ ] Given the backlog entry `docs/backlog/one-bad-credential-refuses-every-credential.md`, when
      the ticket closes, then the entry is deleted.

## Read first

- Touches: `crates/imedge-adapter-php-hub/src/targets.rs`, `crates/imedge-app/src/targets.rs`,
  `crates/imedge-app/src/snmp.rs`, `crates/imedge-contract-tests/`, `docs/backlog/`
- The backlog entry above, and ticket 12's hand-off on credentials only in memory.

## Blocked by

- docs/plan/rust-migration/34-profiles-follow-the-provisional-answers.md

## Mode

unattended; asked for by the maintainer on 2026-11-26.
