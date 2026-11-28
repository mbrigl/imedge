//! The compatibility contract of the local socket: what Icinga Web 2 sends to the node on
//! `/run/imedge/node.sock` and what the PHP node answers, recorded as cases that run against any
//! socket ([API-icinga-via-compat-adapter](../../../docs/adr/API-icinga-via-compat-adapter.md)).
//!
//! - `cases/methods.json` lists every method Icinga Web 2 calls, with its call sites, in the
//!   order the suite runs them.
//! - `cases/<method>.json` holds the cases of a method: the request, the recorded response, and
//!   the places compared by structure.
//! - `php-node.py` starts a PHP node in the fixture the cases expect, and prints the variables of
//!   the fixture.
//! - `cases/peer-link.json` holds the messages of a peer link between a PHP hub and a PHP edge
//!   node, the hub's calls to the node in their order; `php-mesh.py` starts both and records it.
//! - `cases/peer-link-refused-credential.json` holds the hub's credentials with one the node
//!   cannot use, the correct exchange and the PHP node's answers.
//! - The program `imedge-contract` runs the suite against a socket (`run`), or records the
//!   answers of a node into the case files (`record`).
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the JSON-RPC methods of the node and their
//! answers, recorded at a running PHP node.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod case;
pub mod matcher;
pub mod run;
pub mod wire;
