//! The wire form of the local socket: JSON-RPC 2.0 messages framed as netstrings
//! (`<length>:<payload>,`), one connection per request, as Icinga Web 2 opens it.
//!
//! LICENSE-PENDING(im-edge/node@65f829b): interface — netstring framing and the JSON-RPC messages of
//! the control socket.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

// The suite keeps its own netstring framing instead of the node's (`imedge-wire`), so that it stays
// an independent oracle: a framing bug of the node cannot hide in the suite as well.

/// Frames one payload as a netstring.
pub fn frame(payload: &[u8]) -> Vec<u8> {
    let mut out = format!("{}:", payload.len()).into_bytes();
    out.extend_from_slice(payload);
    out.push(b',');
    out
}

/// Splits the first complete netstring off `buffer`, if one is there.
///
/// # Errors
/// When the buffer does not start with a length, a colon, and a payload ended by a comma.
pub fn unframe(buffer: &mut Vec<u8>) -> io::Result<Option<Vec<u8>>> {
    let Some(colon) = buffer.iter().position(|&b| b == b':') else {
        if buffer.len() > 20 || !buffer.iter().all(u8::is_ascii_digit) {
            return Err(invalid("a netstring without a length"));
        }
        return Ok(None);
    };
    let length: usize = std::str::from_utf8(&buffer[..colon])
        .ok()
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| invalid("a netstring length that is not a number"))?;
    let end = colon + 1 + length;
    if buffer.len() <= end {
        return Ok(None);
    }
    if buffer[end] != b',' {
        return Err(invalid("a netstring not ended by a comma"));
    }
    let payload = buffer[colon + 1..end].to_vec();
    buffer.drain(..=end);
    Ok(Some(payload))
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

/// Sends one request on a new connection and returns the message that answers its id.
///
/// Messages with another id, or none, such as notifications, are skipped.
///
/// # Errors
/// When the socket cannot be reached, closes or times out before the answer, or sends a message
/// that is not JSON.
pub fn request(socket: &Path, message: &Value, timeout: Duration) -> io::Result<Value> {
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(&frame(message.to_string().as_bytes()))?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 65536];
    loop {
        while let Some(payload) = unframe(&mut buffer)? {
            let answer: Value = serde_json::from_slice(&payload).map_err(io::Error::other)?;
            if answer.get("id") == Some(&id) && answer.get("method").is_none() {
                return Ok(answer);
            }
        }
        // A signal interrupts a read with a timeout, which Linux does not restart.
        let read = match stream.read(&mut chunk) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            read => read?,
        };
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the socket closed before the answer",
            ));
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_unframes_a_payload() {
        let mut buffer = frame(b"{\"a\":1}");
        assert_eq!(buffer, b"7:{\"a\":1},");
        buffer.extend_from_slice(b"2:{}");
        assert_eq!(unframe(&mut buffer).unwrap(), Some(b"{\"a\":1}".to_vec()));
        assert_eq!(
            unframe(&mut buffer).unwrap(),
            None,
            "the comma is missing yet"
        );
        buffer.push(b',');
        assert_eq!(unframe(&mut buffer).unwrap(), Some(b"{}".to_vec()));
        assert!(buffer.is_empty());
    }

    #[test]
    fn refuses_a_broken_netstring() {
        assert!(unframe(&mut b"x:{},".to_vec()).is_err());
        assert!(unframe(&mut b"2:{}.".to_vec()).is_err());
    }
}
