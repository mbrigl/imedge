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
    /// The length exceeds the most bytes the reader takes for a payload.
    TooLong { length: usize, at_most: usize },
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Length => f.write_str("a netstring without a valid length"),
            Self::Comma => f.write_str("a netstring not ended by a comma"),
            Self::TooLong { length, at_most } => write!(
                f,
                "a netstring of {length} bytes, beyond the {at_most} bytes a payload may take"
            ),
        }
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
/// its payload. Bytes of a frame not yet complete stay in the buffer. A frame whose payload
/// exceeds `at_most` bytes is refused as soon as its length says so, before any of the payload
/// has to be held: whoever reads frames from outside names its bound, so the framing offers no
/// unbounded read.
///
/// # Errors
/// As [`locate_at_most`]. The stream cannot be read further then.
pub fn unframe_at_most(
    buffer: &mut Vec<u8>,
    at_most: usize,
) -> Result<Option<Vec<u8>>, FrameError> {
    let Some((payload, end)) = locate_at_most(buffer, at_most)? else {
        return Ok(None);
    };
    let payload = buffer[payload].to_vec();
    buffer.drain(..end);
    Ok(Some(payload))
}

/// Finds the first complete netstring at the front of `buffer`: the range of its payload and the
/// number of bytes the whole frame takes, or `None` while the frame is not complete. A frame
/// whose payload exceeds `at_most` bytes is refused as soon as its length says so, before any of
/// the payload has to be held.
///
/// # Errors
/// When the buffer does not start with a valid length, a payload is not ended by a comma, or
/// with [`FrameError::TooLong`] for a frame beyond `at_most`.
pub fn locate_at_most(
    buffer: &[u8],
    at_most: usize,
) -> Result<Option<(std::ops::Range<usize>, usize)>, FrameError> {
    let window = &buffer[..buffer.len().min(MAX_LENGTH_DIGITS + 1)];
    let colon = window.iter().position(|&b| b == b':');
    let digits = &buffer[..colon.unwrap_or(buffer.len())];
    if digits.len() > MAX_LENGTH_DIGITS || !digits.iter().all(u8::is_ascii_digit) {
        return Err(FrameError::Length);
    }
    // Nine digits at most fit a usize; the digits so far are a lower bound of the length.
    let length: usize = std::str::from_utf8(digits)
        .ok()
        .and_then(|d| d.parse().ok())
        .unwrap_or(0);
    if length > at_most {
        return Err(FrameError::TooLong { length, at_most });
    }
    let Some(colon) = colon else {
        return Ok(None);
    };
    if digits.is_empty() {
        return Err(FrameError::Length);
    }
    // The colon lies within the window and the length has nine digits at most, so no sum
    // saturates.
    let start = colon.saturating_add(1);
    let end = start.saturating_add(length);
    if buffer.len() <= end {
        return Ok(None);
    }
    if buffer[end] != b',' {
        return Err(FrameError::Comma);
    }
    Ok(Some((start..end, end.saturating_add(1))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bounded read with a bound no length reaches, so that the cases test the form of a
    /// frame; the cases of a bound pass one of their own.
    fn unframe(buffer: &mut Vec<u8>) -> Result<Option<Vec<u8>>, FrameError> {
        unframe_at_most(buffer, usize::MAX)
    }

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
    fn refuses_a_length_beyond_the_most_once_its_digits_say_so() {
        let too_long = |length, at_most| Err(FrameError::TooLong { length, at_most });
        assert_eq!(locate_at_most(b"101:", 100), too_long(101, 100));
        assert_eq!(
            locate_at_most(b"1000", 100),
            too_long(1000, 100),
            "before the colon"
        );
        assert_eq!(locate_at_most(b"100", 100), Ok(None));
        let mut frame = frame(&[b'x'; 100]);
        assert_eq!(locate_at_most(&frame, 100), Ok(Some((4..104, 105))));
        frame.pop();
        assert_eq!(
            locate_at_most(&frame, 100),
            Ok(None),
            "the comma is missing"
        );
        assert_eq!(locate_at_most(b"x", 100), Err(FrameError::Length));
    }

    #[test]
    fn unframes_up_to_the_most_and_refuses_beyond() {
        let mut buffer = frame(&[b'x'; 100]);
        assert_eq!(unframe_at_most(&mut buffer, 100), Ok(Some(vec![b'x'; 100])));
        assert!(buffer.is_empty());
        assert_eq!(
            unframe_at_most(&mut b"101:".to_vec(), 100),
            Err(FrameError::TooLong {
                length: 101,
                at_most: 100
            })
        );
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
