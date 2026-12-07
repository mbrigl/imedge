# A token without a node UUID enrolls a UUID that only the PHP hub knows

**Observed.**
[SEC-enrollment-tokens-by-hub-command §6](../adr/SEC-enrollment-tokens-by-hub-command.md) refuses a
token without a node UUID for a UUID the hub already registered, so that a token cannot take over a
known node. The use case asks `InventoryRepository::node_tenant`, which in SQLite mode reads the
hub's own `nodes` table. That table holds the hub itself and the nodes that linked to the Rust hub
or enrolled at it. It holds none of the PHP hub's nodes until ticket 20 imports them. In SQLite mode
before that import, a token issued without `--node` thus enrolls the UUID of an edge node of the PHP
mesh that never linked to the Rust hub.

The impact: the holder of such a generic token obtains a certificate of the hub's CA with that
node's UUID, and the Rust hub accepts it on its hub link as that node. This is the takeover of a
node's identity that Q-3 and clause 6 exist to prevent, here by an operator's error: a token
issued without `--node`. The real node is not locked out: a later token that names it, of the
same tenant, passes and receives a second certificate of the same UUID; only a token of another
tenant is refused. The PHP mesh does not trust the hub's CA, so the takeover reaches the Rust hub
alone. The ADR's consequences assume that the hub knows every edge node of step 1, which holds in
MySQL mode (ticket 16) and after the import, not before.

Until then, the operator issues the token of each edge node of step 1 with `--node`, as the
README says. Options for the maintainer:

- refuse tokens without a node UUID in SQLite mode until the hub imported the PHP hub's nodes;
- read the UUIDs of the PHP mesh where the hub has them, the certificates of `php-ca/signed/`
  after the switch or the PHP hub's nodes, and refuse a token without a node UUID for them.

**Where.** `Enrollment::fits` in `crates/imedge-app/src/enrollment.rs`, `node_tenant` of
`crates/imedge-adapter-sqlite/src/lib.rs`, the issue of tokens in
`crates/imedge-adapter-admin/src/lib.rs`, and the import of ticket 20.
