# SEC-rest-tls-and-tenant-tokens: The hub serves REST over TLS itself, to clients with tokens bound to one tenant

- **Status:** 🟢 accepted
- **Date:** 2026-12-02
- **Deciders:** Project maintainer
- **Applies to:** the REST adapter, its authentication and its TLS, the listener of the REST interface, the section `[rest]` of the hub's configuration with its certificate and key, and the storage of API tokens on the hub

## Context

[API-versioned-rest-management](API-versioned-rest-management.md) offers the management port as
a versioned REST interface and leaves its authentication and its transport open. G-7 and the
threats of the specification ask that no client sees data of another tenant; they name a REST
client of another tenant as an actor, with the management interface as its boundary. Grafana,
scripts, and automation are the first clients. They are machines, not people at a browser.

A bearer token bound to one tenant decides which tenant's data a client reads. Whoever reads a
token on the wire reads that tenant's data. A bearer token over plain HTTP is exposed to everyone
on the path, and RFC 6750 asks that bearer tokens travel over TLS only. The hub already carries
rustls on `ring` for its hub link
([SEC-no-system-libraries §4](SEC-no-system-libraries.md),
[OPS-one-crate-per-port §8](OPS-one-crate-per-port.md)). The export to ClickHouse sets
the same rule for its own URL
([DAT-icinga-measurements-optionally-to-clickhouse §5](DAT-icinga-measurements-optionally-to-clickhouse.md)).
A local proxy or a test on the host reaches the interface on a loopback address, where the token
does not leave the host.

## Decision

We will serve the REST interface over TLS in the hub itself, allow plain HTTP only on a loopback
address, and authenticate REST clients by bearer tokens that the hub issues, each bound to one
tenant and one role.

1. The hub must serve HTTPS on `[rest] listen` when `[rest]` names a certificate and a key.
2. The certificate and the key must come from the files that `[rest] certificate` and
   `[rest] key` name. The hub's CA may issue that certificate.
3. The REST adapter must use rustls on `ring` through `tokio-rustls`, as the hub link does.
4. The hub may serve plain HTTP only where `[rest] listen` is a loopback address.
5. The hub must refuse to start on a `[rest] listen` beyond the loopback without a certificate
   and a key. Its error must name the setting.
6. The hub must refuse to start when `[rest]` names only one of a certificate and a key.
7. A token belongs to exactly one tenant.
8. A token carries one role: `read` or `admin`.
9. The hub stores only a hash of each token.
10. The hub shows a token once, when it issues it.
11. The REST adapter refuses a request without a valid token.
12. The REST adapter takes the tenant of a request from its token, never from the request.
13. An admin may revoke a token, and a revoked token is refused at once.
14. The hub never logs a token.

**Out of scope:**

- client certificates on the REST interface;
- the renewal of the certificate while the hub runs;
- a proxy in front of the hub. An operator may still put a proxy in front of a loopback listener;
- single sign-on of people through an identity provider.

## Latitude

None.

## Alternatives considered

- **Plain HTTP with a proxy that ends TLS** — a proxy is one more component per installation,
  and nothing in the hub enforces it.
- **Refuse a non-loopback address** — closes the gap and leaves remote clients such as Grafana
  without a way in.
- **Plain HTTP on any address, the risk documented** — a comment in the configuration is no
  control. One setting exposes every token.
- **TLS on every address, loopback included** — a local proxy or a test on the host gains nothing
  from TLS and would need a certificate.
- **OIDC** — needs an identity provider at every installation; machine clients need client
  credentials anyway.
- **The token table of the Icinga Web 2 module** — ties the hub to a database of another product.
- **Client certificates of the IMEdge CA** — hard to hand to Grafana and scripts.

## Sources / Prior art

- [RFC 6750, bearer token usage](https://www.rfc-editor.org/rfc/rfc6750), and its
  [section 5](https://www.rfc-editor.org/rfc/rfc6750#section-5) on the transport.
- [rustls](https://docs.rs/rustls), [tokio-rustls](https://docs.rs/tokio-rustls)
- The same rule for the hub's outgoing HTTP:
  [DAT-icinga-measurements-optionally-to-clickhouse §5](DAT-icinga-measurements-optionally-to-clickhouse.md).

## Consequences

- Positive: Grafana and scripts use a static header; tenant isolation rests on the token.
- Positive: a token leaves the host only inside TLS. No new crate enters the build.
- Negative / trade-offs: tokens are long-lived secrets that operators must rotate.
- Negative / trade-offs: an operator must provide a certificate and a key for a remote listener.
  A client must trust the certificate's issuer.
- Follow-ups: single sign-on for people once a user interface needs it; issuing the REST
  certificate from the hub's CA; reloading a renewed certificate without a restart.

## Enforcement

Tests cite this ADR with `Verifies:`. Together they assert:

- a client reads the REST interface over TLS with a certificate of a test CA;
- the hub refuses a non-loopback `[rest] listen` without a certificate and a key, naming the
  setting;
- the hub accepts plain HTTP on a loopback address;
- the hub refuses a `[rest]` that names only a certificate or only a key;
- a request without a token is refused;
- a token of one tenant reads no data of another tenant;
- a revoked token is refused;
- the token store holds no token in plain text.

The tests, by file:

- `crates/imedge-hub/tests/rest.rs`: `a_client_reads_the_interface_over_tls`,
  `the_hub_refuses_plain_http_beyond_the_loopback`,
  `the_hub_refuses_a_rest_key_open_to_others_and_names_its_files`,
  `a_token_reads_the_nodes_and_the_inventory_of_its_tenant`,
  `a_token_outlives_a_new_database_and_travels_with_the_backup`,
  `an_expired_token_is_refused_as_a_revoked_one_and_marked_in_the_list`, and
  `by_identifier_a_token_gets_its_tenants_objects_alone`;
- `crates/imedge-hub/src/config.rs`:
  `plain_http_beyond_the_loopback_is_refused_naming_the_setting` and
  `a_certificate_without_its_key_is_refused`;
- `crates/imedge-hub/src/composition.rs`:
  `a_rest_key_may_be_read_by_its_group_where_root_or_the_hubs_user_owns_it`;
- `crates/imedge-hub/tests/credentials.rs`:
  `an_admin_token_writes_targets_and_credentials_and_no_secret_leaves_the_hub` and
  `tenants_share_the_defaults_and_reach_no_other_tenants_objects`;
- `crates/imedge-hub/tests/places.rs`:
  `a_token_writes_and_reads_the_places_racks_and_devices_of_its_tenant` and
  `a_device_in_a_rack_of_another_tenant_is_refused_as_in_a_missing_one`;
- `crates/imedge-adapter-rest/tests/isolation.rs`:
  `an_object_of_another_tenant_answers_as_a_missing_one`,
  `a_list_holds_and_counts_no_object_of_another_tenant`,
  `a_token_without_the_role_of_the_operation_is_refused`, and
  `a_request_without_a_valid_token_is_refused`;
- `crates/imedge-adapter-rest/tests/actions.rs`:
  `no_typed_action_reaches_the_objects_of_another_tenant`,
  `no_typed_action_reaches_the_node_of_another_tenant`, and
  `a_read_token_takes_no_action_that_needs_an_admin`;
- `crates/imedge-adapter-rest/tests/special.rs`:
  `no_call_reaches_a_node_for_a_token_of_another_tenant`,
  `a_read_token_changes_nothing_on_a_node`, and
  `a_file_on_the_node_of_another_tenant_is_not_read`;
- `crates/imedge-adapter-admin/src/tokens.rs`:
  `a_token_with_a_lifetime_is_refused_from_its_expiry_on` and
  `a_tampered_expiry_makes_the_file_invalid`.
