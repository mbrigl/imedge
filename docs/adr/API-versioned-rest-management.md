# API-versioned-rest-management: The management port is offered as a versioned REST interface for every client, Icinga Web 2 included

- **Status:** 🟡 proposed
- **Date:** 2026-11-30
- **Deciders:** Project maintainer
- **Applies to:** the REST adapter and the management port

## Context

G-7 asks for an interface without Icinga, SQL, or Redis terms. Today third parties use JSON
endpoints of the Icinga Web 2 module, such as the Grafana endpoints. The Icinga Web 2 module
itself reads and writes the central MySQL database directly and calls nodes through the compat RPC
on the local socket.

On 2026-11-30 the maintainer decided that the hub's interface to the outside must be generic, so
that Grafana and Icinga Web 2 both use it. The default hub does not depend on Icinga Web 2 and
keeps its central inventory in a store of its own, which the module cannot read. The MySQL mode of
[DAT-hub-optionally-on-php-mysql](DAT-hub-optionally-on-php-mysql.md) serves today's module until
the module moves to this interface. That move is a later plan, not step 2.

## Decision

We will offer the management port as a REST interface under `/api/v1` with an OpenAPI document.
That interface serves every client of the hub: Grafana, scripts, and the Icinga Web 2 module.

1. The REST adapter calls only the management port.
2. The REST interface names no SQL table, no Redis position, and no Icinga term.
3. Every request carries a tenant, and the REST adapter returns data of that tenant only.
4. The build generates the OpenAPI document from the code.
5. A breaking change raises the version in the path.
6. The interface must cover each read and each write of today's Icinga Web 2 module. These are
   its accesses to the central database and its calls of the compat RPC. A coverage table lists
   each of them with the operation of the interface that replaces it.
7. An access of the module that the interface does not cover must be named in the coverage table
   with its reason. The maintainer must accept each such gap.
8. For each Grafana endpoint of the module, the interface must offer an operation that returns
   the same data in the interface's own shape.
9. Until its operation exists, a row of the coverage table may name the open ticket of a plan
   that builds it. The test of the table must fail once that ticket's file is gone and the row
   names no operation.

**Out of scope:**

- the authentication method, which
  [SEC-rest-tokens-per-tenant](SEC-rest-tokens-per-tenant.md) decides;
- the port of the Icinga Web 2 module to this interface, which a later plan builds;
- the protocol between the hub and its nodes.

## Latitude

None.

## Alternatives considered

- **gRPC** — less reachable for Grafana, scripts, and the PHP code of Icinga Web 2.
- **Only the compat RPC** — keeps PHP-era terms in every client.
- **Icinga Web 2 keeps its direct database access for good** — the maintainer's earlier answer. It
  ties the hub to the MySQL schema of the PHP project and leaves two interfaces side by side. The
  maintainer replaced it on 2026-11-30.
- **A second interface for Icinga Web 2 only** — two contracts to keep in step for the same data.

## Sources / Prior art

- [axum](https://docs.rs/axum), [utoipa](https://docs.rs/utoipa)
- `icingaweb2-module-imedge` at the analysed commit: its database access, its forms, its CLI
  commands, and its calls of the compat RPC
- [Target architecture](../reference/de/zielarchitektur.md)

## Consequences

- Positive: one interface serves Grafana, scripts, and Icinga Web 2; the hub's store stays its own.
- Positive: the MySQL mode becomes a bridge for today's module, not a permanent second interface.
- Negative / trade-offs: the interface must also write, since the module stores targets and
  credentials through its forms.
- Negative / trade-offs: until the module moves, installations with Icinga Web 2 run the MySQL
  mode.
- Follow-ups: the port of the Icinga Web 2 module.

## Enforcement

- A test asserts that the generated OpenAPI document contains no forbidden term.
- A test asserts tenant isolation.
- A test reads the coverage table. It fails for an access of the module without a row.
- It fails for a row that names no operation of the interface, no accepted gap, and no open
  ticket.
- It fails for a row that names a ticket whose file is gone and no operation.
