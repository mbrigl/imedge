# Ticket: G-12 says what a test decides, and the structural tests cite it

## What to build

G-12 of `docs/SPECIFICATION.md` reads in two halves:

- none of the protocol crates depends on `imedge-domain`, `imedge-app`, an adapter, a crate of
  Icinga, or a crate of the discovery solution;
- the tests of the node that existed before the extraction pass unchanged against the adapters
  built on them.

The extraction of the spec `protocol-crates` closed in pull request #43. No `Verifies:` marker
cites G-12, so `scripts/check-traceability.sh` lists it as pending work
([NUC-decisions-cite-tests §5](../../adr/NUC-decisions-cite-tests.md)). The first half is
decided today by `the_protocol_crates_depend_on_no_crate_of_the_core_or_icinga` and its
neighbours in `crates/imedge-node/tests/architecture.rs`, which cite only the proposed ADRs. The
second half is a condition of the extraction, which the *Strategy* of the specification already
states ("each step is done when the existing suite passes unchanged"). It is no lasting criterion,
and no test can decide it once the tests that pinned the old adapters move: ticket 03 of this
revision moves some of them into the protocol crates. Clause 5 of NUC-decisions-cite-tests asks
that such a criterion is rewritten until a test can decide it.

The draft change, for the human to land or to reword
([NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md)):

> 12. **G-12** — When the protocol crates of SNMP (get, getNext, getBulk, walk, the sweep of
>     discovery, and the trap receiver), ICMP, and TCP are built, none depends on `imedge-domain`,
>     `imedge-app`, an adapter, a crate of Icinga, or a crate of the discovery solution.

The bullet of the *Strategy* on the extraction keeps its condition, written in the past tense
once the human agrees that the extraction is done. No accepted ADR moves with it. The proposed
ADRs of the protocol crates cite G-12 and G-13 as goals served, which stays true.

The same change adds `G-12` to the `Verifies:` markers of the structural tests that decide the
dependencies of the protocol crates.

## Acceptance criteria

- [ ] Given the specification after the change, when `scripts/check-traceability.sh` runs, then
      it no longer lists G-12 as pending.
- [ ] Given a synthetic graph in which a protocol crate depends on `imedge-domain`, when the
      structural test that cites G-12 runs on it, then it fails naming the crate; the case exists
      today in `a_protocol_crate_on_the_core_or_icinga_or_outside_the_workspace_is_found`.
- [ ] Given a synthetic graph in which a protocol crate depends on `imedge-app`, when that test
      runs on it, then it fails naming the crate; the ticket adds the case.
- [ ] Given the change, when `scripts/check-docs.sh` runs, then it passes.

## Read first

- Touches: `docs/SPECIFICATION.md` (G-12 and the *Strategy* bullet on the extraction),
  `crates/imedge-node/tests/architecture.rs` (the markers of the dependency tests of the protocol
  crates).
- [NUC-decisions-cite-tests §5](../../adr/NUC-decisions-cite-tests.md),
  [NUC-documents-are-fixed §2](../../adr/NUC-documents-are-fixed.md).
- [ARC-protocol-crates-beside-the-core](../../adr/ARC-protocol-crates-beside-the-core.md),
  *Enforcement*.

## Blocked by

- None (can start immediately)

## Mode

with the human: the specification is the human's, and only the human lands a change to it.
