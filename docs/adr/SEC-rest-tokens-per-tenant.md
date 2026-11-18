# SEC-rest-tokens-per-tenant: REST clients authenticate with API tokens bound to one tenant

- **Status:** 🟡 proposed
- **Date:** 2026-11-18
- **Deciders:** Project maintainer
- **Applies to:** the REST adapter, its authentication, and the storage of API tokens on the hub

## Context

[API-versioned-rest-management](API-versioned-rest-management.md) leaves the authentication of the
REST interface open. G-7 and the threats of the specification ask that no client sees data of
another tenant. Grafana, scripts, and the Icinga Web 2 module are the first clients. They are
machines, not people at a browser.

## Decision

We will authenticate REST clients by bearer tokens that the hub issues, each bound to one tenant
and one role.

1. A token belongs to exactly one tenant.
2. A token carries one role: `read` or `admin`.
3. The hub stores only a hash of each token.
4. The hub shows a token once, when it issues it.
5. The REST adapter refuses a request without a valid token.
6. The REST adapter takes the tenant of a request from its token, never from the request.
7. An admin may revoke a token, and a revoked token is refused at once.
8. The hub never logs a token.

**Out of scope:** single sign-on of people through an identity provider.

## Latitude

None.

## Alternatives considered

- **OIDC** — needs an identity provider at every installation; machine clients need client
  credentials anyway.
- **The token table of the Icinga Web 2 module** — ties the hub to a database of another product.
- **Client certificates of the IMEdge CA** — hard to hand to Grafana and scripts.

## Sources / Prior art

- [RFC 6750, bearer token usage](https://www.rfc-editor.org/rfc/rfc6750)

## Consequences

- Positive: Grafana and scripts use a static header; tenant isolation rests on the token.
- Negative / trade-offs: tokens are long-lived secrets that operators must rotate.
- Follow-ups: single sign-on for people once a user interface needs it.

## Enforcement

Tests of the REST adapter cite this ADR with `Verifies:`. They assert:

- a request without a token is refused;
- a token of one tenant reads no data of another tenant;
- a revoked token is refused;
- the token store holds no token in plain text.
