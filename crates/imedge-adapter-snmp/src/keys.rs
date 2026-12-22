//! The key cache moved to `proto-snmp` with the client and the trap receiver
//! (ARC-protocol-crates-beside-the-core §15). Its tests stay here and run against the crate's cache
//! and derivation through the crate's hooks for tests, with the port's words translated by
//! `translate`.

use async_snmp::MasterKeys;
use imedge_app::snmp::{AuthProtocol, PrivProtocol, Secret, Security};

use crate::{convert, translate};

/// The crate's key cache, asked with the port's security.
#[derive(Default)]
struct KeyCache(proto_snmp::testing::KeyCache);

impl KeyCache {
    async fn master_keys(&self, security: &Security) -> Result<MasterKeys, Box<async_snmp::Error>> {
        self.0.master_keys(&translate::security(security)).await
    }

    fn len(&self) -> usize {
        self.0.held()
    }
}

/// The crate's derivation of the master keys, of the port's protocols and passwords.
fn derive(
    key: &(AuthProtocol, Secret, Option<(PrivProtocol, Secret)>),
) -> Result<MasterKeys, Box<async_snmp::Error>> {
    let (auth, auth_password, privacy) = key;
    proto_snmp::testing::derive(&(
        translate::auth(*auth),
        translate::secret(auth_password),
        privacy.as_ref().map(|(protocol, password)| {
            (translate::privacy(*protocol), translate::secret(password))
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn security(password: &str) -> Security {
        Security::AuthNoPriv {
            auth: AuthProtocol::Sha1,
            auth_password: Secret::new(password),
        }
    }

    #[tokio::test]
    async fn a_credential_is_derived_once() {
        let cache = KeyCache::default();
        let first = cache.master_keys(&security("password-1")).await.unwrap();
        let again = cache.master_keys(&security("password-1")).await.unwrap();
        cache.master_keys(&security("password-2")).await.unwrap();
        assert_eq!(cache.len(), 2);
        assert_eq!(
            first.auth_master().as_bytes(),
            again.auth_master().as_bytes()
        );
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    // Verifies: G-2
    #[test]
    fn the_cisco_key_extension_equals_the_vectors() {
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../tests/vectors/aes-key-extension.json")).unwrap();
        let password = vectors["password"].as_str().unwrap();
        let engine_id = hex(vectors["engine_id"].as_str().unwrap());
        let cases = vectors["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 12);
        for case in cases {
            let auth = match case["auth"].as_str().unwrap() {
                "MD5" => AuthProtocol::Md5,
                "SHA-1" => AuthProtocol::Sha1,
                "SHA-224" => AuthProtocol::Sha224,
                other => panic!("{other}"),
            };
            let privacy = match case["privacy"].as_str().unwrap() {
                "AES-192C" => PrivProtocol::Aes192C,
                "AES-256C" => PrivProtocol::Aes256C,
                "AES-192" => PrivProtocol::Aes192,
                "AES-256" => PrivProtocol::Aes256,
                other => panic!("{other}"),
            };
            let keys = derive(&(
                auth,
                Secret::new(password),
                Some((privacy, Secret::new(password))),
            ))
            .unwrap();
            let localized = async_snmp::v3::PrivKey::from_master_key(
                keys.priv_master().unwrap(),
                convert::privacy(privacy),
                &engine_id,
            )
            .unwrap();
            assert_eq!(
                localized.encryption_key(),
                hex(case["key"].as_str().unwrap()),
                "{case}"
            );
        }
    }
}
