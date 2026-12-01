# The hexagonal ADR names one crate that wires adapters, the roles ADR two

**Observed.**
[ARC-hexagonal-ports-adapters §5](../adr/ARC-hexagonal-ports-adapters.md) says the composition
root `imedge-node` alone wires adapters to ports.
[ARC-roles-by-composition §5](../adr/ARC-roles-by-composition.md) gives each role a composition
crate of its own, so the hub's crate `imedge-hub` wires adapters too, and the structural test lets
both crates do so. The two clauses disagree in their wording, not in what the code does. Found by
the review of ticket 01 of the hub. The maintainer chose on 2026-12-01 to restate the clause of
the hexagonal ADR at the next normalization rather than by an ADR of its own.

**Where.** `docs/adr/ARC-hexagonal-ports-adapters.md` (*Decision*),
`docs/adr/ARC-roles-by-composition.md` (*Decision*), `crates/imedge-node/tests/architecture.rs`
(`each_composition_crate_may_wire_adapters_and_no_other_crate`).
