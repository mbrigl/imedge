//! The protocol of the hub link (API-hub-link-drops-deleted-nodes §11): the schema of the package
//! `imedge.link.v1`, the code `prost` generates from it, the framing, the version rules, and the
//! sealing key of a hello. The crate performs no I/O. The adapter `imedge-adapter-hub-link`
//! speaks it for an edge node, and `imedge-adapter-node-link` for the hub. The module [`enroll`]
//! holds the enrollment of a node at the hub's CA on the hub link's port
//! (SEC-enrollment-tokens-by-hub-command).
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod enroll;

use std::fmt;
use std::time::Duration;

use bytes::Bytes;
use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::{DhP256HkdfSha256, Kem as _};
use hpke::{Deserializable as _, OpModeR, OpModeS, Serializable as _};
use prost::Message as _;
use tokio_util::codec::LengthDelimitedCodec;
use zeroize::Zeroizing;

/// The messages of major version 1, as `prost` generates them from `proto/`.
#[allow(clippy::all, clippy::pedantic, missing_docs, reason = "generated code")]
pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/imedge.link.v1.rs"));
}

/// The compiled schema as a `FileDescriptorSet` without source information, which the contract
/// test compares with the descriptor set of every released version.
pub const DESCRIPTOR_SET: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/descriptor_set.bin"));

/// The ALPN protocol of the hub link, which both sides announce and require
/// (API-hub-link-drops-deleted-nodes §2).
pub const ALPN: &[u8] = b"imedge-link/1";

/// The major versions of the protocol this build speaks, the highest last.
pub const VERSIONS: &[u32] = &[1];

/// The number of the message kind of an assignment in a frame, which a node names in the kinds
/// of its hello where it takes assignments (API-hub-link-drops-deleted-nodes §5, §8).
pub const ASSIGNMENT_KIND: u32 = 7;

/// The number of the message kind of a call in a frame, which a node names in the kinds of its
/// hello where it answers calls (API-hub-link-drops-deleted-nodes §5, §9).
pub const CALL_KIND: u32 = 9;

/// The number of the message kind of a question for the health in a frame, which a node names in
/// the kinds of its hello where it reports its health (API-hub-link-drops-deleted-nodes §5, §10).
pub const HEALTH_KIND: u32 = 11;

/// The number of the message kind of a read of the trap stream in a frame, which a node names in
/// the kinds of its hello where it offers its trap stream (API-hub-link-drops-deleted-nodes §5,
/// §7).
pub const TRAPS_KIND: u32 = 13;

/// The number of the message kind of a renewal of the node's certificate in a frame
/// (API-node-renews-over-hub-link): a node names it in the kinds of its hello where it renews its
/// certificate over the hub link and takes the answer, and the hub names it in the kinds of its
/// welcome where it takes the renewal from a node.
pub const RENEWAL_KIND: u32 = 15;

/// The message kinds beyond those of the first release that an edge node of this build takes.
pub const KINDS: &[u32] = &[
    ASSIGNMENT_KIND,
    CALL_KIND,
    HEALTH_KIND,
    TRAPS_KIND,
    RENEWAL_KIND,
];

/// The certificate role a message requires of its sender (API-hub-link-drops-deleted-nodes §9): a
/// peer role, which every node certificate of the hub link carries, or the control role, which an
/// operation that changes a metric store or sends a credential requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Required {
    Peer,
    Control,
}

/// The role the sender of `message` must hold, which the receiver checks before it handles the
/// message: the control role for an assignment, which sends credentials, and for a call whose
/// operation changes a metric store or the node's discovery jobs, or has the node poll a target;
/// the peer role for every other kind, the renewal of a node's certificate among them
/// (API-hub-link-drops-deleted-nodes §9, SEC-enrollment-tokens-by-hub-command §9).
pub fn required_role(message: &v1::frame::Message) -> Required {
    use v1::call::Operation;
    use v1::frame::Message;
    match message {
        Message::Assignment(_) => Required::Control,
        Message::Call(call) => match call.operation {
            Some(
                Operation::FlushFile(_)
                | Operation::ForgetFile(_)
                | Operation::DeleteFile(_)
                | Operation::StartDiscovery(_)
                | Operation::StopDiscovery(_)
                | Operation::DropDiscoveryJob(_)
                | Operation::TriggerScenario(_)
                | Operation::ScheduleDeletion(_),
            ) => Required::Control,
            Some(
                Operation::ReadSeries(_)
                | Operation::RenderGraph(_)
                | Operation::ReadFileState(_)
                | Operation::ReadSummaries(_)
                | Operation::ListDiscoveryJobs(_)
                | Operation::ReadDiscoveryJob(_)
                | Operation::Walk(_)
                | Operation::RunScenario(_)
                | Operation::ListScenarios(_)
                | Operation::Describe(_)
                | Operation::ReadPending(_)
                | Operation::RunRrdtool(_)
                | Operation::ListScheduledDeletions(_)
                | Operation::ReadTargetsHealth(_)
                | Operation::StreamDiscoveryJob(_)
                | Operation::ReadChangesBefore(_),
            )
            | None => Required::Peer,
        },
        Message::Hello(_)
        | Message::Welcome(_)
        | Message::Refusal(_)
        | Message::Ping(_)
        | Message::ReadChanges(_)
        | Message::Changes(_)
        | Message::AssignmentTaken(_)
        | Message::Answer(_)
        | Message::ReadHealth(_)
        | Message::HealthReport(_)
        | Message::ReadTraps(_)
        | Message::Traps(_)
        | Message::RenewCertificate(_)
        | Message::CertificateRenewed(_) => Required::Peer,
    }
}

/// The most bytes the encoded message of one frame may take (API-hub-link-drops-deleted-nodes §3).
/// A receiver refuses a longer frame once its length arrives and ends the link.
pub const FRAME_AT_MOST: usize = 64 * 1024 * 1024;

/// How long a side waits without sending a frame before it sends a ping
/// (API-hub-link-drops-deleted-nodes §10).
pub const PING_AFTER: Duration = Duration::from_secs(15);

/// How long a side waits without receiving a frame before it ends the link
/// (API-hub-link-drops-deleted-nodes §10).
pub const SILENCE_AT_MOST: Duration = Duration::from_secs(45);

/// The longest a node waits with its answer to a read of its stream while no entry follows the
/// position (API-hub-link-drops-deleted-nodes §7).
pub const WAIT_AT_MOST: Duration = Duration::from_secs(30);

/// The most bytes of entries an answer to a read of a stream holds
/// (API-hub-link-drops-deleted-nodes §7), well within a frame of [`FRAME_AT_MOST`].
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
/// which the receiver ignores (API-hub-link-drops-deleted-nodes §5).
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

/// The sealing key of one hello (API-hub-link-drops-deleted-nodes §8): a P-256 key pair of
/// DHKEM(P-256, HKDF-SHA256), new for each hello and held in memory only. The hub seals each
/// secret of a credential to its public half.
pub struct SealingKey {
    private: <DhP256HkdfSha256 as hpke::Kem>::PrivateKey,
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
            private,
            public: public.to_bytes().to_vec(),
        }
    }

    /// The secret `sealed` of the field `field` of the credential `credential` in the assignment
    /// `generation`, sealed to the node `node` under this key, opened in memory alone.
    ///
    /// # Errors
    /// When it was sealed to another key, another node, another credential, field, or
    /// generation, or was changed on the way.
    pub fn open(
        &self,
        node: &[u8; 16],
        credential: &[u8; 16],
        generation: u64,
        field: &str,
        sealed: &v1::Sealed,
    ) -> Result<Zeroizing<Vec<u8>>, SealError> {
        let encapped =
            <DhP256HkdfSha256 as hpke::Kem>::EncappedKey::from_bytes(&sealed.encapsulated_key)
                .map_err(|_| SealError)?;
        hpke::single_shot_open::<AesGcm256, HkdfSha256, DhP256HkdfSha256>(
            &OpModeR::Base,
            &self.private,
            &encapped,
            &info(node),
            &sealed.ciphertext,
            &associated(credential, generation, field),
        )
        .map(Zeroizing::new)
        .map_err(|_| SealError)
    }

    /// The public half, as a hello carries it: an uncompressed P-256 point, 65 bytes.
    pub fn public(&self) -> &[u8] {
        &self.public
    }
}

/// A secret that could not be sealed or opened; it names neither the secret nor the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealError;

impl fmt::Display for SealError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the sealed secret does not open, or the sealing key is no P-256 point")
    }
}

impl std::error::Error for SealError {}

/// The HPKE info of a secret sealed to the node `node`: the protocol and the node UUID.
fn info(node: &[u8; 16]) -> Vec<u8> {
    let mut info = b"imedge-link/1 credential\0".to_vec();
    info.extend_from_slice(node);
    info
}

/// The associated data of a secret: the credential UUID, the generation, and the field's name.
fn associated(credential: &[u8; 16], generation: u64, field: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(16 + 8 + field.len());
    aad.extend_from_slice(credential);
    aad.extend_from_slice(&generation.to_be_bytes());
    aad.extend_from_slice(field.as_bytes());
    aad
}

/// Seals the secret `plain` of the field `field` of the credential `credential` in the assignment
/// `generation` to the node `node`, under the public half `public` of the sealing key of its hello
/// (API-hub-link-drops-deleted-nodes §8).
///
/// # Errors
/// When `public` is no P-256 point, or the system has no randomness to give.
pub fn seal(
    public: &[u8],
    node: &[u8; 16],
    credential: &[u8; 16],
    generation: u64,
    field: &str,
    plain: &[u8],
) -> Result<v1::Sealed, SealError> {
    let public =
        <DhP256HkdfSha256 as hpke::Kem>::PublicKey::from_bytes(public).map_err(|_| SealError)?;
    let (encapped, ciphertext) = hpke::single_shot_seal::<AesGcm256, HkdfSha256, DhP256HkdfSha256>(
        &OpModeS::Base,
        &public,
        &info(node),
        plain,
        &associated(credential, generation, field),
    )
    .map_err(|_| SealError)?;
    Ok(v1::Sealed {
        encapsulated_key: encapped.to_bytes().to_vec(),
        ciphertext,
    })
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

    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_highest_shared_version_is_chosen() {
        assert_eq!(choose_version(&[1]), Some(1));
        assert_eq!(choose_version(&[3, 1, 2]), Some(1));
        assert_eq!(choose_version(&[2]), None);
        assert_eq!(choose_version(&[]), None);
    }

    // Verifies: API-hub-link-drops-deleted-nodes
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
        assert!(!format!("{first:?}").contains("private"));
    }

    // A sealed secret opens with the key of the hello it was sealed to, for its node, credential,
    // generation, and field alone, and holds no plain text.
    // Verifies: API-hub-link-drops-deleted-nodes, OPS-hub-link-crates-chosen
    #[test]
    fn a_sealed_secret_opens_for_its_key_node_credential_generation_and_field_alone() {
        let key = SealingKey::generate();
        let other = SealingKey::generate();
        let (node, credential) = ([1u8; 16], [2u8; 16]);
        let secret = b"auth-passphrase-of-the-hub";
        let sealed = seal(key.public(), &node, &credential, 7, "auth-key", secret).unwrap();
        assert!(!sealed.ciphertext.windows(secret.len()).any(|w| w == secret));
        assert_eq!(
            key.open(&node, &credential, 7, "auth-key", &sealed)
                .unwrap()
                .as_slice(),
            secret
        );
        assert!(
            other
                .open(&node, &credential, 7, "auth-key", &sealed)
                .is_err()
        );
        assert!(
            key.open(&[3; 16], &credential, 7, "auth-key", &sealed)
                .is_err()
        );
        assert!(key.open(&node, &[3; 16], 7, "auth-key", &sealed).is_err());
        assert!(
            key.open(&node, &credential, 8, "auth-key", &sealed)
                .is_err()
        );
        assert!(
            key.open(&node, &credential, 7, "priv-key", &sealed)
                .is_err()
        );
        let mut tampered = sealed.clone();
        *tampered.ciphertext.last_mut().unwrap() ^= 1;
        assert!(
            key.open(&node, &credential, 7, "auth-key", &tampered)
                .is_err()
        );
        assert!(seal(&[0x04; 65], &node, &credential, 7, "auth-key", secret).is_err());
        assert!(!SealError.to_string().contains("passphrase"));
    }

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    // A secret sealed once by this build, recorded with its encapsulated key, opens with the key
    // derived from the same seed: the HPKE info (the label and the node UUID) and the associated
    // data (the credential UUID, the generation big-endian, and the field's name) are a contract
    // between the builds of hub and node, and a change of their layout fails here, not at an
    // older node.
    // Verifies: API-hub-link-drops-deleted-nodes, OPS-hub-link-crates-chosen
    #[test]
    fn a_recorded_sealed_secret_opens_with_the_key_of_its_seed() {
        let (private, public) =
            DhP256HkdfSha256::derive_keypair(b"imedge-link known-answer test key");
        let key = SealingKey {
            private,
            public: public.to_bytes().to_vec(),
        };
        assert_eq!(
            key.public(),
            bytes(
                "0412054d20122c263332d85e6837a05e32ea0c80ec981898b37ad1d25e65681f1c\
                 55a51104c619a0f4a56f09e9b7063199c2e09e5b0e503d9fc8c6cb5583277330"
            )
        );
        let sealed = v1::Sealed {
            encapsulated_key: bytes(
                "04e823af3d4083cf3e1d939c5e5b000bb5436c02207f7698f14629d9f376369198\
                 c6bd0d2d9630399dd9dae8d36f57dde90f99a716630aac30d34aa050dd6651f2",
            ),
            ciphertext: bytes(
                "0064f92f63590a3c6aedbaf1b061f3bc2c5c3d476545a2a02e374deb74e1ce487a\
                 ec195a18a51485c990ebbb88",
            ),
        };
        let opened = key
            .open(
                &[0x11; 16],
                &[0x22; 16],
                0x0102_0304_0506_0708,
                "priv-key",
                &sealed,
            )
            .unwrap();
        assert_eq!(opened.as_slice(), b"priv-passphrase-of-the-vector");
    }

    // Each message kind declares its role: what sends a credential or changes a metric store or
    // the node's jobs requires the control role, every other kind the peer role, the renewal of a
    // node's certificate among them.
    // Verifies: API-hub-link-drops-deleted-nodes, SEC-mtls-node-identity-roles
    // Verifies: SEC-enrollment-tokens-by-hub-command
    #[test]
    fn each_message_kind_declares_the_role_it_requires() {
        use v1::call::Operation;
        use v1::frame::Message;
        let call = |operation| {
            Message::Call(v1::Call {
                operation: Some(operation),
                ..v1::Call::default()
            })
        };
        let control = [
            Message::Assignment(v1::Assignment::default()),
            call(Operation::FlushFile(v1::FlushFile::default())),
            call(Operation::StartDiscovery(v1::StartDiscovery::default())),
            call(Operation::StopDiscovery(v1::StopDiscovery::default())),
            call(Operation::ForgetFile(v1::ForgetFile::default())),
            call(Operation::DeleteFile(v1::DeleteFile::default())),
            call(Operation::DropDiscoveryJob(v1::DropDiscoveryJob::default())),
            call(Operation::TriggerScenario(v1::TriggerScenario::default())),
            call(Operation::ScheduleDeletion(v1::ScheduleDeletion::default())),
        ];
        for message in &control {
            assert_eq!(required_role(message), Required::Control, "{message:?}");
        }
        let peer = [
            Message::Hello(v1::Hello::default()),
            Message::Ping(v1::Ping {}),
            Message::Changes(v1::Changes::default()),
            Message::AssignmentTaken(v1::AssignmentTaken::default()),
            Message::Answer(v1::Answer::default()),
            Message::ReadHealth(v1::ReadHealth::default()),
            Message::HealthReport(v1::HealthReport::default()),
            Message::RenewCertificate(v1::RenewCertificate::default()),
            Message::CertificateRenewed(v1::CertificateRenewed::default()),
            call(Operation::ReadSeries(v1::ReadSeries::default())),
            call(Operation::RenderGraph(v1::RenderGraph::default())),
            call(Operation::ListDiscoveryJobs(v1::ListDiscoveryJobs {})),
            call(Operation::ReadDiscoveryJob(v1::ReadDiscoveryJob::default())),
            call(Operation::ReadFileState(v1::ReadFileState::default())),
            call(Operation::ReadSummaries(v1::ReadSummaries::default())),
            call(Operation::Walk(v1::Walk::default())),
            call(Operation::RunScenario(v1::RunScenario::default())),
            call(Operation::ListScenarios(v1::ListScenarios {})),
            call(Operation::Describe(v1::Describe {})),
            call(Operation::ReadPending(v1::ReadPending::default())),
            call(Operation::RunRrdtool(v1::RunRrdtool::default())),
            call(Operation::ListScheduledDeletions(
                v1::ListScheduledDeletions::default(),
            )),
            call(Operation::ReadTargetsHealth(v1::ReadTargetsHealth {})),
            call(Operation::StreamDiscoveryJob(
                v1::StreamDiscoveryJob::default(),
            )),
            call(Operation::ReadChangesBefore(
                v1::ReadChangesBefore::default(),
            )),
        ];
        for message in &peer {
            assert_eq!(required_role(message), Required::Peer, "{message:?}");
        }
    }

    // Verifies: API-hub-link-drops-deleted-nodes
    #[test]
    fn the_ping_comes_well_before_the_silence_ends_a_link() {
        assert_eq!(PING_AFTER, Duration::from_secs(15));
        assert_eq!(SILENCE_AT_MOST, Duration::from_secs(45));
        assert_eq!(Liveness::default().ping_after, PING_AFTER);
        assert_eq!(Liveness::default().silence_at_most, SILENCE_AT_MOST);
    }
}
