# Ticket: Receive SNMP traps and informs and forward them to Icinga

## What to build

Step 2 of the migration: the hub, after every edge node runs Rust.

An operator sees the SNMP traps of a target in Icinga and over REST. An edge node listens for
traps and informs of v1, v2c, and v3, matches each to a target and its credential, acknowledges
each inform, and keeps the traps of each target in the state store, bounded per target. It
forwards each trap to the hub through the mesh. The hub sends it to the Icinga API as an event of
the matching host. The management port lists the recent traps of a target, and the REST adapter
offers that list. A trap from an unknown sender or with wrong v3 credentials is counted and
dropped.

## Acceptance criteria

- [ ] Given a simulator that sends a v1, a v2c, and a v3 trap and a v2c inform, when the edge node
      receives them, then each is stored for its target and the inform is acknowledged.
- [ ] Given a v3 trap with a wrong key, when it arrives, then it is dropped, counted, and the key
      appears in no log.
- [ ] Given a received trap and a running hub, when the hub forwards it, then a test double of the
      Icinga API receives one event for the matching host.
- [ ] Given a hub that is unreachable, when traps arrive, then the edge node keeps them and forwards
      them once the hub returns.
- [ ] Given two tenants, when a client of one requests the traps of a target of the other, then the
      request is refused.

## Read first

- Touches: `crates/imedge-adapter-snmp/`, `crates/imedge-adapter-icinga/`,
  `crates/imedge-adapter-rest/`, `crates/imedge-domain/`, `crates/imedge-app/`
- G-10 of [`SPECIFICATION.md`](../../SPECIFICATION.md#goals--success-criteria).
- [SEC-device-access-read-only](../../adr/SEC-device-access-read-only.md),
  [DAT-embedded-store-replaces-redis](../../adr/DAT-embedded-store-replaces-redis.md),
  [SEC-rest-tokens-per-tenant](../../adr/SEC-rest-tokens-per-tenant.md).
- Glossary: **Target**, **Credential**, **Tenant**.

## Blocked by

- docs/plan/rust-migration/16-icinga-ingest.md
- docs/plan/rust-migration/17-rest-v1.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks the handling of v3 credentials against Q-4.
