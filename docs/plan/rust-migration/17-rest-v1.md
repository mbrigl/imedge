# Ticket: Offer the management port as REST version 1

## What to build

Step 2 of the migration: the hub, after every edge node runs Rust.

An integrator reads nodes, inventory, measurements, graphs, and discovery results over REST with an
OpenAPI document, without Icinga, SQL, or Redis terms. Every request carries a token bound to one
tenant. The JSON endpoints of the Icinga Web 2 module for Grafana are covered in substance, and so
is everything the module reads from the central database today, so that it can move to REST.

## Acceptance criteria

- [ ] Given the generated OpenAPI document, when it is searched for table names, Redis positions, or
      Icinga terms, then none is found.
- [ ] Given two tenants, when one requests the other's data, then the request is refused.
- [ ] Given a request without a token or with a revoked token, when it arrives, then it is refused.
- [ ] Given each query the Icinga Web 2 module runs against the central database today, when the
      OpenAPI document is read, then an endpoint answers it.
- [ ] Given a Grafana data source on the REST interface, when a dashboard shows devices, interfaces,
      and measurements, then it renders; the dashboard is attached.

## Read first

- Touches: `crates/imedge-adapter-rest/`, `crates/imedge-app/`
- [API-versioned-rest-management](../../adr/API-versioned-rest-management.md),
  [SEC-rest-tokens-per-tenant](../../adr/SEC-rest-tokens-per-tenant.md).
- Glossary: **Management port**, **Tenant**.

## Blocked by

- docs/plan/rust-migration/15-configuration-distribution.md
- docs/plan/rust-migration/16-icinga-ingest.md

## Mode

unattended under [OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md); the
review checks tenant isolation and token handling.
