//! Everything an edge node does only for the PHP hub (ARC-php-schema-in-shared-crate). The
//! translation of inventory records into the change stream entries the PHP hub writes into its
//! central schema is the shared crate `imedge-php-schema`'s (§2). `stream` answers the hub's
//! reading of the change stream with these entries (§5); `mesh` holds the routing messages and
//! the peer types of the PHP mesh (§3); `link` holds the node's peer links in that mesh and routes
//! over them (§3); `trust` holds the trust in the hub's CA and the transition mode for its
//! certificates (§4); `php_node` reads what the migration of a PHP edge node takes over from it,
//! among them the rows it wrote to the hub; `compare` holds the rows the hub wrote and the RRD
//! files of a PHP and a Rust edge node against each other in the shadow operation, for the program
//! `imedge-shadow-compare`; `hub_db` reads the hub's database through the `mysql` client, for that
//! program and for the migration.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod compare;
pub mod hub_db;
pub mod link;
pub mod mesh;
pub mod php_node;
pub mod stream;
pub mod targets;
pub mod trust;
