# Ticket: G-5 names the deviations the compatibility contract records

## What to build

A drafted change of the specification, which the maintainer decides
([NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md)).

G-5 reads: "When Icinga Web 2 talks to a Rust node over the local socket, every call of the
recorded compatibility contract shall return what the PHP node returns." Step 1 moved past that
text. The contract suite holds cases whose correct answer deviates from the PHP node's, each with
its reason and the PHP node's response (`deviation` of `crates/imedge-contract-tests`): `snmp.*`
takes an address as `ip:port` or as an object and walks where the PHP node fails (ticket 12), the
node refuses an `rrd.graph` that writes a file or names a daemon (ticket 30,
`docs/backlog/rrdtool-commands-confined.md`), and the hub's refused credential (ticket 35). The
tests decide the suite with its deviations, not the text of G-5.

Draft:

> **G-5** — When Icinga Web 2 talks to a Rust node over the local socket, every call of the
> recorded compatibility contract shall return what the PHP node returns, except where the
> contract records a deviation with its reason and the PHP node's response.

Accepted ADRs it would move: none; API-icinga-via-compat-adapter (proposed) cites G-5 and stays
true.

## Acceptance criteria

- [ ] Given the maintainer's decision, when `docs/SPECIFICATION.md` is read, then G-5 says what
      the contract suite decides, or the ticket records why it stays.
- [ ] Given the tree, when `scripts/check-docs.sh` runs, then it passes.

## Read first

- Touches: `docs/SPECIFICATION.md`
- `docs/ARCHITECTURE.md`, `imedge-contract-tests`: what a deviation holds.

## Blocked by

- None (can start immediately)

## Mode

with the human: the specification is the human's.
