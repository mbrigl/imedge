# Enrollment tokens are issued and revoked by the hub's command alone, not over REST

**Observed.** [SEC-enrollment-on-hub-link-port §3](../adr/SEC-enrollment-on-hub-link-port.md)
lets a REST token of the role `admin` issue an enrollment token of its own tenant, never with the
role admin, and lets an admin revoke an unused one; its enforcement names a test that a token
issued over REST never carries the role admin or another tenant. Ticket 15 of the hub built the
issue, the list, and the revocation through the admin socket alone (`imedge-hub enrollment`).
The maintainer's decision 5 of 2026-12-01 keeps tenants and tokens off REST: "Tokens are
therefore not a REST operation." The two disagree; the human decides whether the REST routes
come, or the clause changes in a new ADR.

**Where.** `crates/imedge-adapter-rest/`, and the requests `enrollment-issue`, `enrollments`,
and `enrollment-revoke` of `crates/imedge-adapter-admin/src/lib.rs`, which the routes would call
through the same token file.
