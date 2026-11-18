# Architecture — IMEdge Node (Rust)

> The system **as it stands today**: the parts it is built from, what each is responsible for, and
> how they fit together. It holds no rule and no decision. It names the ADR behind each structural
> choice; where it disagrees with an accepted ADR, the ADR is right and this document is stale. It
> is updated in the same change as the structure it describes
> ([NUC-documents-are-fixed](adr/NUC-documents-are-fixed.md)).
>
> **Last design revision:** 2026-11-13, due after 50 changes. The revision that took the count
> moves the date; the number is this project's to set; a sensor counts the changes outside
> `docs/` since the commit that set the date and says when the next is due
> ([NUC-design-is-revised §4](adr/NUC-design-is-revised.md)).

## Context

What sits outside the system and what crosses its boundary. A diagram earns its place here more
than anywhere else, and none beats one that has stopped being true.

No code exists yet. The PHP node that this project replaces, and the interfaces it keeps, are
described in [`reference/README.md`](reference/README.md). The structure the code takes is
proposed in [ARC-hexagonal-ports-adapters](adr/ARC-hexagonal-ports-adapters.md) and
[ARC-roles-by-composition](adr/ARC-roles-by-composition.md); the way there is the plan under
[`plan/rust-migration/`](plan/rust-migration/spec.md).

Outside the system, once built: monitored devices (SNMP and further protocols), PHP nodes of the
same mesh during the mixed operation, the central MySQL database, rrdcached and rrdtool, Icinga 2,
Icinga Web 2, and further clients of the REST interface.

## Building blocks

The parts the system is made of, each with one responsibility, named in the vocabulary of
[`GLOSSARY.md`](GLOSSARY.md). One level deep, deeper only where the size of a part earns it. The
golden path and the test pattern an agent copies from are named here.

- **<Part>** — what it is responsible for, what it deliberately does not do, and the ADR that
  put it there.

TODO — fill in once there is more than one part.

## How it runs

The few paths worth following end to end, such as a request, a job, or a build, and where state
lives between them. Only what a newcomer would otherwise reconstruct from code.

TODO — fill in once there is more than one part to connect.
