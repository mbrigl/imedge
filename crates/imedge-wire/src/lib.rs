//! The wire form the node shares between its peer link and its local socket: JSON-RPC 2.0
//! messages, each framed as a netstring, as `schema/php-hub/mesh-protocol.md` describes, and the
//! stream positions those messages name in the form of Redis stream IDs, and the bound in bytes of
//! an answer that holds a list.
//!
//! The compat RPC frames the local socket for Icinga Web 2 this way, and the PHP-hub adapter
//! frames its peer link to the PHP hub the same way, so the code is shared
//! (ARC-php-hub-rows-in-adapter §3). The crate computes and performs no I/O: its codec frames for
//! a connection the caller holds. The routing
//! messages and the peer types of the PHP mesh stay in the PHP-hub adapter.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the netstring framing and the JSON-RPC
//! messages of the node's control socket and peer links, rebuilt from the description.
// The crate counts toward a bound that a peer, a client, or a file fills, so its arithmetic
// is checked or saturating, or an `#[allow]` names why it cannot overflow (docs/CONVENTIONS.md,
// "Every input from outside names its bound"). A test bounds what it feeds itself.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod answer;
pub mod codec;
pub mod jsonrpc;
pub mod netstring;
pub mod stream_id;
