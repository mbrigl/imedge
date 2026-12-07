# hub-rows.py in its plain mode may poll the Rust node's targets under derived UUIDs

**Observed.** Ticket 17 of the hub ran `crates/imedge-contract-tests/hub-rows.py --hubs` against
the PHP hub of `php-mesh.py`. In its first run the Rust edge node polled its two targets under
UUIDv5s derived from their addresses (`Identities::derived`), not under the UUIDs of `[bench]
uuids`, so neither hub held a row for `RUST_TARGET` or `SECOND_TARGET`. The PHP hub hands a node
it links to the targets its database assigns it (`snmp.setKnownTargets`), and those replace the
targets of `[bench]` with their UUIDs, as the docstring of `rust-node.py` says; the PHP hub's
database assigned the node none. `--hubs` therefore assigns the node its two targets in the PHP
hub's database before it starts, and puts the PHP hub's rows of the two targets back at the end.

The plain mode of ticket 11 assigns no target to the Rust node either. Whether its comparison of
the PHP and the Rust node still finds the Rust node's rows under `RUST_TARGET`, or has compared
empty sets since the PHP hub began to hand its targets to a Rust node, was not checked: no run of
the plain mode took place in ticket 17. The plain mode fails when a table holds no row, so an
identity problem would show as a failure, not as a false pass, unless the PHP database still held
rows of an earlier run.

**Where.** `crates/imedge-contract-tests/hub-rows.py` (`main` without `--hubs`,
`feed_the_php_edge`, `assign_the_targets`), and `crates/imedge-contract-tests/rust-node.py`
(`give_the_hub_its_targets`, which does for `--mesh` what `--hubs` does here).

The human decides whether the plain mode assigns the targets as `--hubs` does; one run of the
plain mode on a fresh `php-mesh.py` settles whether it is needed.
