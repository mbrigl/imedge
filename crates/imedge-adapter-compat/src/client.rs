//! A client of the local socket, for the command line: one request, one response, framed as the
//! compat RPC frames them.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use imedge_wire::jsonrpc::{self, Message, Request};
use imedge_wire::netstring;
use serde_json::Value;
use uuid::Uuid;

/// The code of the error by which a node refuses a method it does not know, such as one of a
/// program from before the method.
pub use imedge_wire::jsonrpc::METHOD_NOT_FOUND;

/// The most bytes the payload of the node's answer may take: the bound of a frame on the node's
/// peer links, over which it passes on the answer of another node. The node's own answers of a
/// discovery job's results or of a page of a walk have no byte bound and may pass it with text of
/// control characters or binary values; the call then fails.
pub const ANSWER_AT_MOST: usize = 64 * 1024 * 1024;

/// Calls `method` with `params` on the node whose local socket is `socket`, or through it on the
/// node `target`. The outer error is the socket's; the inner one the response's.
///
/// # Errors
/// When the socket cannot be reached, or closes before it answers.
pub fn call(
    socket: &Path,
    method: &str,
    params: Value,
    target: Option<Uuid>,
) -> io::Result<Result<Value, jsonrpc::Error>> {
    let mut stream = UnixStream::connect(socket)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", socket.display())))?;
    let mut request = Request::new(1, method, params);
    if let Some(target) = target {
        request
            .extra
            .insert(jsonrpc::TARGET.into(), Value::from(target.to_string()));
    }
    stream.write_all(&netstring::frame(&Message::Request(request).to_bytes()))?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if let Some(payload) = netstring::unframe_at_most(&mut buffer, ANSWER_AT_MOST)? {
            return match Message::parse(&payload) {
                Ok(Message::Response(response)) => Ok(response.outcome),
                Ok(_) => Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the node answered with no response",
                )),
                Err(e) => Err(io::Error::new(io::ErrorKind::InvalidData, e.reason)),
            };
        }
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the node closed the socket before it answered",
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}
