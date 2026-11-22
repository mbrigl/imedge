//! Netstring framing: each message travels as `<length>:<payload>,`, the length in decimal
//! digits, counting the bytes of the payload.

use std::fmt;

/// The most digits of a length the PHP nodes read: they look for the colon within the first ten
/// bytes of a frame and refuse a frame whose length has more digits.
pub const MAX_LENGTH_DIGITS: usize = 9;

/// Why a byte stream holds no valid netstring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    /// The frame does not start with one to nine decimal digits and a colon.
    Length,
    /// The payload is not followed by a comma.
    Comma,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Length => "a netstring without a valid length",
            Self::Comma => "a netstring not ended by a comma",
        })
    }
}

impl std::error::Error for FrameError {}

impl From<FrameError> for std::io::Error {
    fn from(error: FrameError) -> Self {
        Self::new(std::io::ErrorKind::InvalidData, error)
    }
}

/// Frames one payload as a netstring.
pub fn frame(payload: &[u8]) -> Vec<u8> {
    let mut out = format!("{}:", payload.len()).into_bytes();
    out.extend_from_slice(payload);
    out.push(b',');
    out
}

/// Splits the first complete netstring off the front of `buffer`, if one is there, and returns
/// its payload. Bytes of a frame not yet complete stay in the buffer.
///
/// # Errors
/// When the buffer does not start with a valid length, or a payload is not ended by a comma.
/// The stream cannot be read further then.
pub fn unframe(buffer: &mut Vec<u8>) -> Result<Option<Vec<u8>>, FrameError> {
    let Some((payload, end)) = locate(buffer)? else {
        return Ok(None);
    };
    let payload = buffer[payload].to_vec();
    buffer.drain(..end);
    Ok(Some(payload))
}

/// Finds the first complete netstring at the front of `buffer`: the range of its payload and the
/// number of bytes the whole frame takes, or `None` while the frame is not complete.
///
/// # Errors
/// As [`unframe`].
pub fn locate(buffer: &[u8]) -> Result<Option<(std::ops::Range<usize>, usize)>, FrameError> {
    let window = &buffer[..buffer.len().min(MAX_LENGTH_DIGITS + 1)];
    let Some(colon) = window.iter().position(|&b| b == b':') else {
        if buffer.len() > MAX_LENGTH_DIGITS || !buffer.iter().all(u8::is_ascii_digit) {
            return Err(FrameError::Length);
        }
        return Ok(None);
    };
    let digits = &buffer[..colon];
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(FrameError::Length);
    }
    let length: usize = std::str::from_utf8(digits)
        .ok()
        .and_then(|d| d.parse().ok())
        .ok_or(FrameError::Length)?;
    let end = colon + 1 + length;
    if buffer.len() <= end {
        return Ok(None);
    }
    if buffer[end] != b',' {
        return Err(FrameError::Comma);
    }
    Ok(Some((colon + 1..end, end + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_unframes_a_payload() {
        let mut buffer = frame(b"{\"a\":1}");
        assert_eq!(buffer, b"7:{\"a\":1},");
        buffer.extend_from_slice(b"2:{}");
        assert_eq!(unframe(&mut buffer), Ok(Some(b"{\"a\":1}".to_vec())));
        assert_eq!(unframe(&mut buffer), Ok(None), "the comma is missing yet");
        buffer.push(b',');
        assert_eq!(unframe(&mut buffer), Ok(Some(b"{}".to_vec())));
        assert!(buffer.is_empty());
    }

    #[test]
    fn waits_for_a_length_split_across_reads() {
        let mut buffer = b"12".to_vec();
        assert_eq!(unframe(&mut buffer), Ok(None));
        buffer.extend_from_slice(b":hello, world,");
        assert_eq!(unframe(&mut buffer), Ok(Some(b"hello, world".to_vec())));
    }

    #[test]
    fn takes_an_empty_payload() {
        assert_eq!(unframe(&mut b"0:,".to_vec()), Ok(Some(Vec::new())));
    }

    #[test]
    fn refuses_a_broken_netstring() {
        assert_eq!(unframe(&mut b"x:{},".to_vec()), Err(FrameError::Length));
        assert_eq!(unframe(&mut b":{},".to_vec()), Err(FrameError::Length));
        assert_eq!(unframe(&mut b"2:{}.".to_vec()), Err(FrameError::Comma));
        assert_eq!(unframe(&mut b"x".to_vec()), Err(FrameError::Length));
    }

    #[test]
    fn refuses_a_length_of_ten_digits() {
        assert_eq!(
            unframe(&mut b"1234567890".to_vec()),
            Err(FrameError::Length)
        );
        assert_eq!(
            unframe(&mut b"1234567890:".to_vec()),
            Err(FrameError::Length)
        );
        assert_eq!(unframe(&mut b"123456789".to_vec()), Ok(None));
        assert_eq!(unframe(&mut b"123456789:".to_vec()), Ok(None));
    }
}
