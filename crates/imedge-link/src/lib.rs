//! The protocol of the hub link (API-hub-node-protocol §11): the schema of the package
//! `imedge.link.v1`, the code `prost` generates from it, the framing, the version rules, and the
//! sealing key of a hello. The crate performs no I/O. The adapter `imedge-adapter-hub-link`
//! speaks it for an edge node, and `imedge-adapter-node-link` for the hub.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::fmt;
use std::time::Duration;

use bytes::Bytes;
use hpke::Serializable as _;
use hpke::kem::{DhP256HkdfSha256, Kem as _};
use prost::Message as _;
use tokio_util::codec::LengthDelimitedCodec;

/// The messages of major version 1, as `prost` generates them from `proto/`.
#[allow(clippy::all, clippy::pedantic, missing_docs, reason = "generated code")]
pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/imedge.link.v1.rs"));
}

/// The compiled schema as a `FileDescriptorSet` without source information, which the contract
/// test compares with the descriptor set of every released version.
pub const DESCRIPTOR_SET: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/descriptor_set.bin"));

/// The ALPN protocol of the hub link, which both sides announce and require
/// (API-hub-node-protocol §2).
pub const ALPN: &[u8] = b"imedge-link/1";

/// The major versions of the protocol this build speaks, the highest last.
pub const VERSIONS: &[u32] = &[1];

/// The most bytes the encoded message of one frame may take (API-hub-node-protocol §3). A
/// receiver refuses a longer frame once its length arrives and ends the link.
pub const FRAME_AT_MOST: usize = 64 * 1024 * 1024;

/// How long a side waits without sending a frame before it sends a ping
/// (API-hub-node-protocol §10).
pub const PING_AFTER: Duration = Duration::from_secs(15);

/// How long a side waits without receiving a frame before it ends the link
/// (API-hub-node-protocol §10).
pub const SILENCE_AT_MOST: Duration = Duration::from_secs(45);

/// The longest a node waits with its answer to a read of its stream while no entry follows the
/// position (API-hub-node-protocol §7).
pub const WAIT_AT_MOST: Duration = Duration::from_secs(30);

/// The most bytes of entries an answer to a read of a stream holds (API-hub-node-protocol §7),
/// well within a frame of [`FRAME_AT_MOST`].
pub const ANSWER_AT_MOST: usize = 16 * 1024 * 1024;

/// When a side of a link sends a ping, and when it ends a silent link: [`PING_AFTER`] and
/// [`SILENCE_AT_MOST`] by default, shorter in a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Liveness {
    /// How long the side sends no frame before it sends a ping.
    pub ping_after: Duration,
    /// How long the side receives no frame before it ends the link.
    pub silence_at_most: Duration,
}

impl Default for Liveness {
    fn default() -> Self {
        Liveness {
            ping_after: PING_AFTER,
            silence_at_most: SILENCE_AT_MOST,
        }
    }
}

/// The codec of the frames: a 4-byte big-endian length, then that many bytes of one message,
/// at most [`FRAME_AT_MOST`] (OPS-hub-link-crates-chosen §4).
pub fn codec() -> LengthDelimitedCodec {
    LengthDelimitedCodec::builder()
        .length_field_length(4)
        .big_endian()
        .max_frame_length(FRAME_AT_MOST)
        .new_codec()
}

/// The payload of a frame that carries `message`, for the codec of [`codec`].
pub fn encode(message: v1::frame::Message) -> Bytes {
    Bytes::from(
        v1::Frame {
            message: Some(message),
        }
        .encode_to_vec(),
    )
}

/// The message of the payload of a frame; none for a message kind this build does not know,
/// which the receiver ignores (API-hub-node-protocol §5).
///
/// # Errors
/// When the payload is no frame of the schema.
pub fn decode(payload: &[u8]) -> Result<Option<v1::frame::Message>, prost::DecodeError> {
    Ok(v1::Frame::decode(payload)?.message)
}

/// The highest major version that both this build and a node speak, which announced `offered`
/// in its hello; none where they share no version.
pub fn choose_version(offered: &[u32]) -> Option<u32> {
    VERSIONS
        .iter()
        .rev()
        .find(|version| offered.contains(version))
        .copied()
}

/// The sealing key of one hello (API-hub-node-protocol §8): a P-256 key pair of
/// DHKEM(P-256, HKDF-SHA256), new for each hello and held in memory only. The hub seals each
/// secret of a credential to its public half.
pub struct SealingKey {
    _private: <DhP256HkdfSha256 as hpke::Kem>::PrivateKey,
    public: Vec<u8>,
}

impl SealingKey {
    /// A new key pair from the system's random generator.
    ///
    /// # Panics
    /// When the system has no randomness to give.
    pub fn generate() -> Self {
        let (private, public) = DhP256HkdfSha256::gen_keypair();
        SealingKey {
            _private: private,
            public: public.to_bytes().to_vec(),
        }
    }

    /// The public half, as a hello carries it: an uncompressed P-256 point, 65 bytes.
    pub fn public(&self) -> &[u8] {
        &self.public
    }
}

/// Whether `public` is the public half of a sealing key, as a hello carries it.
pub fn is_sealing_key(public: &[u8]) -> bool {
    <<DhP256HkdfSha256 as hpke::Kem>::PublicKey as hpke::Deserializable>::from_bytes(public).is_ok()
}

impl fmt::Debug for SealingKey {
    /// Shows the public half alone, so that no log holds the private one.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealingKey")
            .field("public", &self.public)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Verifies: API-hub-node-protocol
    #[test]
    fn the_highest_shared_version_is_chosen() {
        assert_eq!(choose_version(&[1]), Some(1));
        assert_eq!(choose_version(&[3, 1, 2]), Some(1));
        assert_eq!(choose_version(&[2]), None);
        assert_eq!(choose_version(&[]), None);
    }

    // Verifies: API-hub-node-protocol
    #[test]
    fn each_sealing_key_is_new_and_a_p256_point() {
        let first = SealingKey::generate();
        let second = SealingKey::generate();
        assert_eq!(first.public().len(), 65);
        assert_eq!(first.public()[0], 0x04, "the uncompressed form of SEC 1");
        assert_ne!(first.public(), second.public());
        assert!(is_sealing_key(first.public()));
        assert!(!is_sealing_key(&first.public()[1..]));
        assert!(!is_sealing_key(&[0x04; 65]), "a point off the curve");
        assert!(!format!("{first:?}").contains("_private"));
    }

    // Verifies: API-hub-node-protocol
    #[test]
    fn the_ping_comes_well_before_the_silence_ends_a_link() {
        assert_eq!(PING_AFTER, Duration::from_secs(15));
        assert_eq!(SILENCE_AT_MOST, Duration::from_secs(45));
        assert_eq!(Liveness::default().ping_after, PING_AFTER);
        assert_eq!(Liveness::default().silence_at_most, SILENCE_AT_MOST);
    }
}
