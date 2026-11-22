//! The netstring framing as a codec of `tokio-util`, for a connection that carries frames, such
//! as a peer link or the local socket (OPS-crates-chosen-per-port §8). It frames and splits
//! payloads; what a payload means is the caller's.

use bytes::{Buf, BytesMut};
use tokio_util::codec::{Decoder, Encoder};

use crate::netstring::locate;

/// Splits a byte stream into the payloads of its netstrings, and frames payloads as netstrings.
#[derive(Debug, Default, Clone, Copy)]
pub struct NetstringCodec;

impl Decoder for NetstringCodec {
    type Item = Vec<u8>;
    type Error = std::io::Error;

    fn decode(&mut self, buffer: &mut BytesMut) -> Result<Option<Vec<u8>>, std::io::Error> {
        let Some((payload, end)) = locate(buffer)? else {
            return Ok(None);
        };
        let payload = buffer[payload].to_vec();
        buffer.advance(end);
        Ok(Some(payload))
    }
}

impl Encoder<Vec<u8>> for NetstringCodec {
    type Error = std::io::Error;

    fn encode(&mut self, payload: Vec<u8>, buffer: &mut BytesMut) -> Result<(), std::io::Error> {
        buffer.extend_from_slice(format!("{}:", payload.len()).as_bytes());
        buffer.extend_from_slice(&payload);
        buffer.extend_from_slice(b",");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_frames_split_across_reads() {
        let mut codec = NetstringCodec;
        let mut buffer = BytesMut::from(&b"7:{\"a\":1},2:{"[..]);
        assert_eq!(
            codec.decode(&mut buffer).unwrap(),
            Some(b"{\"a\":1}".to_vec())
        );
        assert_eq!(codec.decode(&mut buffer).unwrap(), None);
        buffer.extend_from_slice(b"},");
        assert_eq!(codec.decode(&mut buffer).unwrap(), Some(b"{}".to_vec()));
        assert!(buffer.is_empty());
    }

    #[test]
    fn encodes_what_frame_writes() {
        let mut buffer = BytesMut::new();
        NetstringCodec
            .encode(b"{\"a\":1}".to_vec(), &mut buffer)
            .unwrap();
        assert_eq!(
            &buffer[..],
            crate::netstring::frame(b"{\"a\":1}").as_slice()
        );
    }

    #[test]
    fn refuses_a_broken_frame() {
        let error = NetstringCodec
            .decode(&mut BytesMut::from(&b"2:{}."[..]))
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{error}");
    }
}
