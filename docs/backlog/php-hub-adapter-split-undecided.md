# Whether to split the PHP-hub adapter is undecided

**Observed.** `imedge-adapter-php-hub` holds two kinds of parts behind the one Cargo feature
`php-hub` of `imedge-node`:

- the parts needed while PHP nodes share the mesh: the peer link, the mesh with its routing
  messages and peer types, and the trust in the PHP hub's CA with the transition mode;
- the parts that serve only the PHP hub: the rows and their translation, the change stream in the
  hub's form, the reader of the hub's database, and the migration of a PHP edge node.

`targets.rs`, which answers the hub's calls that set the credentials and targets, stands between
them. A Rust hub that keeps speaking the PHP mesh protocol needs the first kind and not the
second. One crate and one feature cannot leave out the second alone.

**Where.** `crates/imedge-adapter-php-hub` (`link.rs`, `mesh.rs`, `trust.rs` against `rows.rs`,
`stream.rs`, `hub_db.rs`, `php_node.rs`, `translation.toml`, and `targets.rs`),
`crates/imedge-node/Cargo.toml` (`[features]`), and ARC-php-hub-rows-in-adapter, which puts
everything in one adapter.

**When it is due.** In step 2, once the Rust hub's protocol is decided
([ARC-roles-by-composition §5](../adr/ARC-roles-by-composition.md)). Whether it keeps speaking
the PHP mesh protocol decides whether the split is worth it. Splitting would mean a crate or a
feature for the PHP mesh apart from the PHP hub's rows, and an ADR that revises
ARC-php-hub-rows-in-adapter. Estimate: about a day.
