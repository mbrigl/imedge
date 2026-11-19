# API-versioned-rest-management: The management port is offered as a versioned REST interface

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the REST adapter and the management port

## Context

G-7 asks for an interface without Icinga, SQL, or Redis terms. Today third parties use JSON
endpoints of the Icinga Web 2 module, such as the Grafana endpoints.

## Decision

We will offer the management port as a REST interface under `/api/v1` with an OpenAPI document.

1. The REST adapter calls only the management port.
2. The REST interface names no SQL table, no Redis position, and no Icinga term.
3. Every request carries a tenant, and the REST adapter returns data of that tenant only.
4. The build generates the OpenAPI document from the code.
5. A breaking change raises the version in the path.

**Out of scope:** the authentication method, which a later decision sets.

## Latitude

None.

## Alternatives considered

- **gRPC** — less reachable for Grafana and scripts.
- **Only the compat RPC** — keeps PHP-era terms in every client.

## Sources / Prior art

- [axum](https://docs.rs/axum), [utoipa](https://docs.rs/utoipa)

## Consequences

- Positive: clients other than Icinga Web 2 use IMEdge.
- Negative / trade-offs: two interfaces exist side by side, since Icinga Web 2 keeps its direct
  database access and the compat RPC.
- Follow-ups: authentication of the REST interface.

## Enforcement

A test asserts that the generated OpenAPI document contains no forbidden term. A test asserts tenant
isolation.
