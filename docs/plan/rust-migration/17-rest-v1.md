# Ticket: Offer the management port as REST version 1

## What to build

An integrator reads nodes, inventory, measurements, graphs, and discovery results over REST with an
OpenAPI document, without Icinga, SQL, or Redis terms. Every request carries a tenant. The JSON
endpoints of the Icinga Web 2 module for Grafana are covered in substance. Authentication follows
the decision taken in the first ticket.

## Acceptance criteria

- [ ] Given the generated OpenAPI document, when it is searched for table names, Redis positions, or
      Icinga terms, then none is found.
- [ ] Given two tenants, when one requests the other's data, then the request is refused.
- [ ] Given a Grafana data source on the REST interface, when a dashboard shows devices, interfaces,
      and measurements, then it renders; the dashboard is attached.

## Read first

- Touches: `crates/imedge-adapter-rest/`, `crates/imedge-app/`
- [API-versioned-rest-management](../../adr/API-versioned-rest-management.md).
- Glossary: **Management port**, **Tenant**.

## Blocked by

- docs/plan/rust-migration/15-configuration-distribution.md
- docs/plan/rust-migration/16-icinga-ingest.md

## Mode

with the human: it touches peer links, certificates, credentials, or tenant isolation, which
[OPS-claude-code-human-merges](../../adr/OPS-claude-code-human-merges.md) keeps with the human.
