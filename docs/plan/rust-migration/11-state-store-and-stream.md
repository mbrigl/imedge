# Ticket: Keep inventory records and the change stream in redb

## What to build

A hub reads a Rust node's change stream as it reads a PHP node's. The scheduler and the target
health are ported with the PHP behaviour, including the events for interfaces going up or down and
for reboots. The state store keeps inventory records with checksums and writes each change with its
stream entry in one transaction. The management port reads changes forwards and backwards; the
compat adapter shows positions in the format of today. A node started from an imported configuration
begins its stream above the last position the hub stored.

## Acceptance criteria

- [ ] Given the same scenario results, when they are applied, then the stream entries equal those of
      the PHP node in table, action, key, checksum, key properties, and value.
- [ ] Given the compatibility suite, when the cases of `streamDbChanges` and `getDbStream` run, then
      they pass.
- [ ] Given a process killed during a write, when the node restarts, then no acknowledged change is
      missing.
- [ ] Given the scheduler and the PHP scheduler with the same targets, when their slots are
      compared, then the distribution is equal.

## Read first

- Touches: `crates/imedge-adapter-store/`, `crates/imedge-domain/`, `crates/imedge-app/`,
  `crates/imedge-adapter-compat/`
- [DAT-embedded-store-replaces-redis](../../adr/DAT-embedded-store-replaces-redis.md),
  [API-mixed-operation-compatible](../../adr/API-mixed-operation-compatible.md).
- Glossary: **State store**, **Change stream**, **Stream position**.

## Blocked by

- docs/plan/rust-migration/10-snmp-scenarios.md
- docs/plan/rust-migration/07-compat-node-methods.md

## Mode

with the human: it touches the compatibility contract, which
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md) keeps with the human.
