# ARC-composition-roots-only-wire: Ports and adapters, wired by a composition root per role

- **Status:** ⚪ superseded by [ARC-protocol-crates-beside-the-core](ARC-protocol-crates-beside-the-core.md)
- **Date:** 2026-12-07
- **Deciders:** Project maintainer
- **Applies to:** all crates under crates/
- **Supersedes:** [ARC-hexagonal-ports-adapters](ARC-hexagonal-ports-adapters.md)

## Context

[ARC-hexagonal-ports-adapters](ARC-hexagonal-ports-adapters.md) shapes the code as ports and
adapters around a domain without I/O. Its clause 5 names `imedge-node` as the only crate that
wires adapters to ports. [ARC-roles-by-composition §5](ARC-roles-by-composition.md) later gave each
role a composition crate of its own, so the hub's crate `imedge-hub` wires adapters too. The
structural test already lets both crates do so. The two clauses disagree in their wording, not in
what the code does (`docs/backlog/hexagonal-wiring-clause-names-one-crate.md`). On 2026-12-01
the maintainer chose to restate the clause at the next normalization. This proposal offers to do
it now, because the design revision of 2026-12-07 found a second force on the same clause.

Neither ADR says what a composition root may hold besides the wiring. The hub's crate has grown
use cases of its own while the hub plan ran:

- `compare.rs` of `imedge-hub` holds the comparison of the PHP hub with the Rust hub in shadow
  operation: the reading of both stores, the settling of a lag, the known differences, and the
  comparison of RRD series. It is about 2,450 lines. It runs `rrdtool` itself, beside the RRD
  adapter `imedge-adapter-rrd`, which runs it for the edge node.
- `switch.rs` of `imedge-hub` runs the steps of the switch of the hub through `bash -c`, and
  `migrate_php.rs` of `imedge-hub` runs the edge's program.

The cost showed in the reviews of the hub plan. Ticket 21, the shadow operation, needed five
rounds of review. Its fake store never reached the path that is real in SQLite mode, and its
`rrdtool fetch` ran without flushing rrdcached, which the RRD adapter knows to do. Ticket 22, the
switch, needed two rounds for refusals after a side effect: "nothing changed" after the PHP unit
was already stopped, and a failure past the stop that leaves both hubs down. A use case in the
application crate is tested with fakes of its ports, so its tests reach each failure without a
process or a store. A use case inside the composition root has no port to fake, so its tests run
processes or none.

G-4 and Q-5 rest on the comparison of the shadow operation, and G-11's switch rests on the switch
of the hub. The fitting entry of the catalogue is
[ports and adapters](../../.agents/skills/propose-adr/concepts/ports-and-adapters.md). Its *Does
not fit* names a team that will not keep the split: "without its test, it erodes". The composition
root is where this project's split eroded, because no test looked there.

The maintainer has not been asked the questions of the `propose-adr` skill for this proposal. The
design revision ran unattended, so the questions stand in its hand-off.

## Decision

We will shape the code as ports and adapters, wired by one composition root per role that holds
no use case.

1. The domain crate must hold the models and the logic. It must perform no I/O.
2. The domain crate must not depend on a crate of tokio, sqlx, redb, rustls, reqwest, axum, or any
   collector library.
3. The application crate must hold the use cases and the port traits. It must depend only on the
   domain crate and pure utility crates.
4. Each adapter crate must implement one or more port traits. It must depend on the application
   crate.
5. Only the composition crates of [ARC-roles-by-composition §5](ARC-roles-by-composition.md) may
   wire adapters to ports: `imedge-node` for the edge, and `imedge-hub` for the hub.
6. An adapter crate must not depend on another adapter crate.
7. A composition crate must read its configuration, build the adapters, and hand them to use
   cases. It must map each command of its program to a use case.
8. A composition crate must hold no use case. The logic of a command must be a use case of the
   application crate behind ports. Examples are the comparison of two hubs and the switch of the
   hub.
9. A composition crate must start no process outside its tests. Outside tests, only an adapter
   may start a process, behind a port. Examples are `rrdtool`, a shell, and another program of
   this project.

**Out of scope:** which ports exist; the ADRs of the categories API and DAT and the plan add them.
How a use case that a single command runs is cut into ports is the ticket's to decide.

## Latitude

- What counts as a pure utility crate: `docs/CONVENTIONS.md`, set by the golden path.
- Whether the hub's use cases stand in modules of the application crate or in a crate of their
  own beside it needs no ADR while clause 3 holds for that crate.

## Alternatives considered

- **Restate clause 5 at the next normalization** — the maintainer's choice of 2026-12-01. It fixes
  the wording at no cost now. It leaves clauses 7 to 9 undecided, and the next command of a
  composition root grows as `compare.rs` did.
- **Supersede only clause 5** — names both composition crates and nothing more. The cheapest
  record, but it gives the composition roots no rule that a test decides.
- **Keep the transitional commands where they are** — the comparison and the switch serve the
  migration from the PHP hub and lose their use once the operator accepts the Rust hub. Moving
  them costs two tickets for code with an end. Against it: the shadow operation and the switch run
  at every installation that migrates. Their defects so far came from the missing seam, and they
  stay until the last installation has switched.
- **A third program for the tools of the migration** — a crate and program of their own for
  `compare`, `switch`, and `migrate-php`. It empties the hub's composition root but keeps the use
  cases in a composition root, and it is a third program to package.

## Sources / Prior art

- [ARC-hexagonal-ports-adapters](ARC-hexagonal-ports-adapters.md), whose clauses 1 to 4 and 6
  stand here unchanged.
- [ARC-roles-by-composition](ARC-roles-by-composition.md), clause 5.
- The catalogue entry on ports and adapters:
  [ports-and-adapters](../../.agents/skills/propose-adr/concepts/ports-and-adapters.md)
- [Target architecture, section 3](../reference/de/zielarchitektur.md), whose table names the
  composition root as the place that wires adapters per role and reads the configuration.
- The reviews of tickets 21 and 22 of the hub plan, and the design revision of 2026-12-07.

## Consequences

- Positive: the comparison and the switch are tested with fakes of their ports, as every other
  use case is. A new command of a program has one place to go.
- Positive: the rrdtool calls of both roles go through one adapter, so a flush or a locale is set
  once.
- Negative / trade-offs: two refactoring tickets move code that works and passed its reviews. New
  port traits appear for reading RRD series and for controlling services.
- Negative / trade-offs: the structural test reads the sources of the composition crates, not only
  `cargo metadata`.
- Follow-ups: the move of the hub's comparison into the application crate; the move of the switch
  and the migration of a PHP node of the role all-in-one behind ports; the deletion of the backlog
  entry on the wiring clause once this ADR is accepted.
- Follow-ups: the flip of the status lines moves the citations of ARC-hexagonal-ports-adapters in
  the same change. Its 14 `Verifies:` markers then cite this ADR, since
  `scripts/check-traceability.sh` fails a marker that cites a superseded ADR. The clause numbers 1
  to 6 stay. The citations in `docs/CONVENTIONS.md`, `docs/ARCHITECTURE.md`, and the comments of
  the crates move too, and the index row moves to *Superseded and rejected*.

## Enforcement

The structural test `crates/imedge-node/tests/architecture.rs` carries over the tests of
ARC-hexagonal-ports-adapters for clauses 1 to 6. It fails when a crate outside the two
composition crates wires adapters.

A test of the same file reads the sources of both composition crates under `src/`. It fails on a
use of `std::process::Command` outside a `#[cfg(test)]` module, so that clause 9 holds. Each of
these tests cites this ADR with `Verifies:`.

**Not mechanically decidable:** clauses 7 and 8, whether code of a composition crate is wiring or
a use case. The review of a change to a composition crate holds them.
