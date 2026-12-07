//! The enrollment of a node at the hub's CA (SEC-enrollment-tokens-by-hub-command): the ALPN
//! protocol of its connection, its frame bound, the messages of the package `imedge.enroll.v1`, and
//! the text of a one-time token. Like the rest of the crate it performs no I/O.
//!
//! The text of a token holds its identifier, its secret, the SHA-256 fingerprint of the hub's CA
//! certificate (§3), and the hub's node UUID, each part in lower-case hexadecimal, of 16, 32, 32,
//! and 16 bytes: `imedge-enroll-1.<identifier>.<secret>.<fingerprint>.<hub>`. The hub's UUID lets
//! the node refuse another node's certificate of the same CA before it sends the secret. Neither
//! the text nor the secret appears in a `Debug` or `Display` of this module.

use std::fmt;

use tokio_util::codec::LengthDelimitedCodec;
use zeroize::Zeroizing;

/// The messages of major version 1, as `prost` generates them from `proto/`.
#[allow(clippy::all, clippy::pedantic, missing_docs, reason = "generated code")]
pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/imedge.enroll.v1.rs"));

    impl std::fmt::Debug for EnrollRequest {
        /// Shows all but the secret, so that no log holds it (SEC-enrollment-tokens-by-hub-command
        /// §8).
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("EnrollRequest")
                .field("token_id", &self.token_id)
                .field("certificate_request", &self.certificate_request)
                .field("name", &self.name)
                .finish_non_exhaustive()
        }
    }
}

/// The ALPN protocol of an enrollment, under which the hub's listener requests no client
/// certificate (SEC-enrollment-tokens-by-hub-command §1).
pub const ALPN: &[u8] = b"imedge-enroll/1";

/// The most bytes the encoded message of one frame of an enrollment may take
/// (SEC-enrollment-tokens-by-hub-command §2).
pub const FRAME_AT_MOST: usize = 64 * 1024;

/// The codec of the frames of an enrollment: the framing of the hub link, a 4-byte big-endian
/// length, with the bound [`FRAME_AT_MOST`].
pub fn codec() -> LengthDelimitedCodec {
    LengthDelimitedCodec::builder()
        .length_field_length(4)
        .big_endian()
        .max_frame_length(FRAME_AT_MOST)
        .new_codec()
}

/// The prefix of a token's text, which names the form and its version.
pub const TOKEN_PREFIX: &str = "imedge-enroll-1";

/// The bytes of a token's secret.
pub const SECRET_BYTES: usize = 32;

/// A one-time token as its text carries it: the identifier, the secret, the fingerprint of the
/// hub's CA certificate, and the hub's node UUID. The secret is zeroed when the token is dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenText {
    pub id: [u8; 16],
    secret: Zeroizing<[u8; SECRET_BYTES]>,
    /// The SHA-256 digest of the hub's CA certificate in DER.
    pub fingerprint: [u8; 32],
    /// The hub's node UUID, which the hub's certificate must carry.
    pub hub: [u8; 16],
}

/// A text that is no token; it names neither the text nor any part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAToken;

impl fmt::Display for NotAToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the text is no enrollment token: {TOKEN_PREFIX}. followed by an identifier, a \
             secret, a fingerprint, and the hub's UUID in hexadecimal, separated by dots"
        )
    }
}

impl std::error::Error for NotAToken {}

impl TokenText {
    /// The token of `id` and `secret` at the hub `hub` of the CA of `fingerprint`.
    pub fn new(
        id: [u8; 16],
        secret: [u8; SECRET_BYTES],
        fingerprint: [u8; 32],
        hub: [u8; 16],
    ) -> Self {
        TokenText {
            id,
            secret: Zeroizing::new(secret),
            fingerprint,
            hub,
        }
    }

    /// The token a text holds, surrounding white space aside.
    ///
    /// # Errors
    /// When the text is not of the form of a token.
    pub fn parse(text: &str) -> Result<Self, NotAToken> {
        let mut parts = text.trim().split('.');
        if parts.next() != Some(TOKEN_PREFIX) {
            return Err(NotAToken);
        }
        let mut id = [0u8; 16];
        let mut secret = Zeroizing::new([0u8; SECRET_BYTES]);
        let mut fingerprint = [0u8; 32];
        let mut hub = [0u8; 16];
        unhex(parts.next().ok_or(NotAToken)?, &mut id)?;
        unhex(parts.next().ok_or(NotAToken)?, secret.as_mut())?;
        unhex(parts.next().ok_or(NotAToken)?, &mut fingerprint)?;
        unhex(parts.next().ok_or(NotAToken)?, &mut hub)?;
        if parts.next().is_some() {
            return Err(NotAToken);
        }
        Ok(TokenText {
            id,
            secret,
            fingerprint,
            hub,
        })
    }

    /// The secret, which goes into a request alone.
    pub fn secret(&self) -> &[u8; SECRET_BYTES] {
        &self.secret
    }

    /// The text an operator receives once, in a buffer that is zeroed when dropped.
    pub fn text(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(String::with_capacity(16 + 2 * (16 + 32 + 32 + 16) + 4));
        text.push_str(TOKEN_PREFIX);
        for part in [
            &self.id[..],
            &self.secret[..],
            &self.fingerprint[..],
            &self.hub[..],
        ] {
            text.push('.');
            for byte in part {
                text.push(char::from(HEX[usize::from(byte >> 4)]));
                text.push(char::from(HEX[usize::from(byte & 0x0f)]));
            }
        }
        text
    }
}

impl fmt::Debug for TokenText {
    /// Shows the identifier and the fingerprint alone, never the secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenText")
            .field("id", &self.id)
            .field("fingerprint", &self.fingerprint)
            .field("hub", &self.hub)
            .finish_non_exhaustive()
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

/// Fills `into` from the hexadecimal `text` of exactly its length.
fn unhex(text: &str, into: &mut [u8]) -> Result<(), NotAToken> {
    let digits = text.as_bytes();
    if digits.len() != 2 * into.len() {
        return Err(NotAToken);
    }
    let value = |digit: u8| match digit {
        b'0'..=b'9' => Ok(digit - b'0'),
        b'a'..=b'f' => Ok(digit - b'a' + 10),
        b'A'..=b'F' => Ok(digit - b'A' + 10),
        _ => Err(NotAToken),
    };
    let (pairs, _) = digits.as_chunks::<2>();
    for (byte, [high, low]) in into.iter_mut().zip(pairs) {
        *byte = value(*high)? << 4 | value(*low)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The text of a token reads back as the same identifier, secret, and fingerprint, and holds
    // nothing else; neither its Debug nor a refused text shows the secret.
    // Verifies: SEC-enrollment-tokens-by-hub-command
    #[test]
    fn a_token_text_reads_back_and_shows_its_secret_nowhere_else() {
        let token = TokenText::new([0x11; 16], [0xab; 32], [0x5c; 32], [0x0d; 16]);
        let text = token.text();
        assert_eq!(
            text.as_str(),
            format!(
                "imedge-enroll-1.{}.{}.{}.{}",
                "11".repeat(16),
                "ab".repeat(32),
                "5c".repeat(32),
                "0d".repeat(16)
            )
        );
        let read = TokenText::parse(&format!("  {}\n", text.as_str())).unwrap();
        assert_eq!(read, token);
        assert_eq!(read.secret(), &[0xab; 32]);
        assert!(!format!("{token:?}").contains("ab, ab") && !format!("{token:?}").contains("171"));

        let upper = text.to_uppercase().replace("IMEDGE-ENROLL-1", TOKEN_PREFIX);
        assert_eq!(TokenText::parse(&upper).unwrap(), token);
        for wrong in [
            String::new(),
            text.replace(TOKEN_PREFIX, "imedge-enroll-2"),
            format!("{}.00", text.as_str()),
            text[..text.len() - 2].to_owned(),
            text.replacen('a', "g", 1),
            text.replacen('.', ":", 2),
        ] {
            let refused = TokenText::parse(&wrong).unwrap_err();
            assert!(!refused.to_string().contains("abab"), "{refused}");
        }
    }

    // The request of an enrollment shows its token's identifier but not its secret.
    // Verifies: SEC-enrollment-tokens-by-hub-command
    #[test]
    fn a_request_shows_no_secret() {
        let request = v1::EnrollRequest {
            token_id: vec![1; 16],
            secret: b"secret-of-the-token-0123456789ab".to_vec(),
            certificate_request: "-----BEGIN CERTIFICATE REQUEST-----".into(),
            name: "edge-01".into(),
        };
        let shown = format!("{request:?}");
        assert!(
            shown.contains("edge-01") && shown.contains("token_id"),
            "{shown}"
        );
        assert!(
            !shown.contains("secret") && !shown.contains("115, 101"),
            "{shown}"
        );
    }
}
