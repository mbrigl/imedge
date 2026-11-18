# Ticket: Record the compatibility contract of the local socket

## What to build

A developer can run a suite against any socket that tells whether it behaves like the PHP node
for Icinga Web 2. The session completes the list of methods Icinga Web 2 calls, starting from the
31 found by a code search and including names composed at run time. It records request and
response of each method, error cases included, at a running PHP node, and turns them into a
suite in its own crate. Fields that change by nature, such as timestamps and UUIDs, are compared
by structure. Stream positions in the format of Redis streams are part of the contract.

## Acceptance criteria

- [ ] Given the suite and a running PHP node, when the suite runs against its socket, then every
      case passes.
- [ ] Given each method of the list, when the suite is read, then it holds at least one success case
      and one error case for it.
- [ ] Given `streamDbChanges`, `getDbStream`, and `streamDiscoveryJobResults`, when their cases run,
      then the positions `+`, `-`, `0-0`, and `<ms>-<n>` are covered.

## Read first

- Touches: `crates/imedge-contract-tests/`, `docs/GLOSSARY.md`
- [API-icinga-via-compat-adapter](../../adr/API-icinga-via-compat-adapter.md).
- Glossary: **Compat RPC**, **Compatibility contract**, **Stream position**.
- [`reference/de/zielarchitektur.md`](../../reference/de/zielarchitektur.md), section 11: the 31
  methods.

## Blocked by

- docs/plan/rust-migration/02-baseline.md

## Mode

with the human: it touches the compatibility contract, which
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md) keeps with the human.
