//! The wire form the node shares between its peer link and its local socket: JSON-RPC 2.0
//! messages, each framed as a netstring, as `schema/php-hub/mesh-protocol.md` describes, and the
//! stream positions those messages name in the form of Redis stream IDs.
//!
//! The compat RPC frames the local socket for Icinga Web 2 this way, and the PHP-hub adapter
//! frames its peer link to the PHP hub the same way, so the code is shared
//! (ARC-php-hub-rows-in-adapter §3). The crate computes and performs no I/O: its codec frames for
//! a connection the caller holds. The routing
//! messages and the peer types of the PHP mesh stay in the PHP-hub adapter.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — the netstring framing and the JSON-RPC
//! messages of the node's control socket and peer links, rebuilt from the description.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod codec;
pub mod jsonrpc;
pub mod netstring;
pub mod stream_id;
