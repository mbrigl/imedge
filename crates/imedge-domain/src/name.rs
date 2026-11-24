//! Name-based UUIDs (RFC 9562, version 5), computed with the SHA-1 of `sha1`.

use sha1::{Digest, Sha1};
use uuid::Uuid;

/// The UUIDv5 of `name` in `namespace`.
pub fn uuid_v5(namespace: &Uuid, name: &[u8]) -> Uuid {
    let mut hash = Sha1::new();
    hash.update(namespace.as_bytes());
    hash.update(name);
    let digest = hash.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_sha1_bytes(bytes).into_uuid()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_based_uuid_is_that_of_rfc_9562() {
        // The UUID of the PHP node's scenario sysInfo, Uuid::uuid5 of ramsey/uuid.
        let namespace = Uuid::parse_str("6926f443-42cd-48db-b5d7-83cb29a540b2").unwrap();
        assert_eq!(
            uuid_v5(&namespace, b"sysInfo").to_string(),
            "fa0d446f-0e10-50f6-ae2b-cc5907b3f39d"
        );
    }
}
