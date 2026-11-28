# The support of the PHP hub cannot be left out of a build

**Observed.** `crates/imedge-node/Cargo.toml` depends on `imedge-adapter-php-hub` without a
feature, so every build of the node carries the PHP hub's support. Five modules of the node use
the adapter:

- `peer_links.rs`: the peer links of the PHP mesh and the transition mode of its certificates;
- `config.rs`: `HubTrust`, the RSA CA of the PHP hub;
- `stream_view.rs`: the translation of the change stream into the PHP hub's rows;
- `main.rs` and `migrate_php.rs`: `imedge migrate-php`, which reads the hub's database and adopts
  the rows a PHP node wrote.

The feature `hub` names the role of the Rust hub, not the PHP hub. In step 1 a build without the
adapter is of no use: without the mesh protocol, the change stream for the hub, and
`snmp.setKnownTargets`, an edge node polls and stores locally but talks to no one.

**Where.** `crates/imedge-node/Cargo.toml` (`[features]`), the five modules above,
`scripts/check-build.sh` (`role_tests`), `crates/imedge-adapter-php-hub`.

**When it is due.** In step 2, once a Rust hub speaks a protocol of its own
(ARC-roles-by-composition §5, in the edge's crate `imedge-node`):

1. Add a feature `php-hub`, `dep:imedge-adapter-php-hub`, on by default, and put the five modules
   behind `cfg(feature = "php-hub")`. Without it, `migrate-php` and the PHP trust section go.
2. Add a build without `php-hub` to `role_tests`, so the separation holds.
3. Decide whether to split the adapter. Mesh, link, and trust are needed while PHP nodes share
   the mesh. Rows, translation, the hub's database, and the migration serve only the PHP hub. The
   split depends on whether the Rust hub keeps speaking the PHP mesh protocol.

Estimate: half a day to a day for steps 1 and 2; 1.5 to 2 days with the split.
