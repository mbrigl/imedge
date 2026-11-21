# ARC-php-hub-rows-in-adapter: Only an adapter of the node knows the PHP hub's tables

- **Status:** 🟡 proposed
- **Date:** 2026-11-21
- **Deciders:** Project maintainer
- **Applies to:** scenario destinations, inventory records in the domain and the state store, and the crate `crates/imedge-adapter-php-hub/`

## Context

The PHP hub writes a node's change stream into its MySQL database without translating it. Each
stream entry already names a table, a key, and column values, so a PHP node knows the hub's schema.
In step 1 a Rust edge node talks to that PHP hub unchanged
([API-mixed-operation-compatible](API-mixed-operation-compatible.md)), so its stream has to carry
the same rows. In step 2 the Rust hub serves Rust nodes only and may replace the protocol. In MySQL
mode it writes the same tables for Icinga Web 2
([DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md)); in SQLite mode it keeps
its own schema ([DAT-central-store-own-schema](DAT-central-store-own-schema.md)).

The maintainer asked on 2026-11-21 that the node not know the MySQL structure. Its logic should
stay free of the PHP hub, and what serves only that hub should sit in one place that step 2 can
move or drop. [ARC-protocol-neutral-scenarios](ARC-protocol-neutral-scenarios.md) already keeps
the mapping in the domain; until now its destination named an inventory table.

## Decision

We will make scenario destinations and the state store work on inventory records of the domain,
and translate them into the tables, keys, columns, and checksums of the PHP hub only in the
adapter `imedge-adapter-php-hub`.

1. An inventory record has a type of the domain, such as an interface or a sensor, a key, and
   fields. Its names are chosen for the domain, not copied from MySQL.
2. The state store keeps records and their changes in this form. Change detection works on the
   records.
3. The adapter holds the translation as data: record type to table, field to column, and key to
   key properties. It computes the checksums of the PHP hub over the translated row.
4. The change stream reaches the PHP hub (`node.streamDbChanges`) and Icinga Web 2 (`getDbStream`)
   only through the adapter. Positions keep the form of Redis stream IDs there.
5. No crate other than the adapter names a table or a column of the PHP hub's schema. Test data
   and golden files are the exception.

**Out of scope:** the protocol between the Rust hub and Rust nodes in step 2, and whether the hub
of step 2 reuses the translation for MySQL mode.

## Latitude

None.

## Alternatives considered

- **Destinations name PHP tables and columns, as today.** This is the smallest translation from
  PHP. The PHP hub's schema then runs through the domain, the scenarios, and the state store. Step
  2 would have to unpick it from every scenario.
- **The hub translates.** That is the clean end state. It is impossible in step 1, where the hub is
  the unchanged PHP hub.
- **Translate inside the compat RPC adapter.** It serves Icinga Web 2 permanently. Mixing in what
  serves only the PHP hub would hide the part step 2 can drop.

## Sources / Prior art

- The PHP hub's ingest of `node.streamDbChanges` (inventory-feature at the analysed commit of
  [`reference/README.md`](../reference/README.md)).
- [Target architecture, section 10](../reference/de/zielarchitektur.md).

## Consequences

- Positive:
  - The node's domain, scenarios, and state store carry no MySQL names.
  - A further technique such as gNMI writes the same records.
  - The PHP-hub part is one crate that step 2 can move to the hub or drop.
- Negative / trade-offs:
  - One more translation layer.
  - Golden comparisons with the PHP node have to pass through the adapter.
  - A checksum mismatch with the PHP hub can only show up in the adapter's tests.
- Follow-ups:
  - The scenario ticket defines the record types and the translation data.
  - The state store and stream ticket routes the stream through the adapter.

## Enforcement

A test in `imedge-adapter-php-hub` replays the golden scenario results through the translation and
compares them with the PHP node's stream entries in table, action, key, checksum, key properties,
and value. A check searches every crate except the adapter for the table names of the schema
description, test data excluded, and fails on a hit. Both tests cite this ADR with a `Verifies:`
marker.
