//! The key cache: the master keys of each SNMPv3 credential, derived once. The password-to-key
//! algorithm of RFC 3414 hashes a megabyte per password. A client then localizes the master keys
//! to the engine of its target: a few dozen bytes for most protocols, but for AES-192C, AES-256C,
//! and 3DES with a short hash the key extension of Reeder runs the expansion of a megabyte again
//! per step. The client cache (`clients`) keeps the client, so that this happens once per target.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use async_snmp::MasterKeys;
use imedge_app::snmp::{AuthProtocol, PrivProtocol, Secret, Security};
use tokio::sync::OnceCell;

use crate::convert;

/// The most credentials the cache holds; past that it starts again empty.
const CAPACITY: usize = 10_000;

type Key = (AuthProtocol, Secret, Option<(PrivProtocol, Secret)>);

#[derive(Default)]
pub struct KeyCache {
    /// One cell per credential, so that requests of a new credential wait for one derivation
    /// instead of each deriving; the lock is held only to find the cell.
    cells: Mutex<HashMap<Key, Arc<OnceCell<MasterKeys>>>>,
}

impl KeyCache {
    /// The master keys of a credential with authentication.
    pub async fn master_keys(
        &self,
        security: &Security,
    ) -> Result<MasterKeys, Box<async_snmp::Error>> {
        let key: Key = match security {
            Security::NoAuthNoPriv => {
                return Err(async_snmp::Error::Config(
                    "a user without authentication has no keys".into(),
                )
                .boxed());
            }
            Security::AuthNoPriv {
                auth,
                auth_password,
            } => (*auth, auth_password.clone(), None),
            Security::AuthPriv {
                auth,
                auth_password,
                privacy,
                priv_password,
            } => (
                *auth,
                auth_password.clone(),
                Some((*privacy, priv_password.clone())),
            ),
        };
        let cell = {
            let mut cells = self.cells.lock().unwrap_or_else(PoisonError::into_inner);
            if cells.len() >= CAPACITY && !cells.contains_key(&key) {
                cells.clear();
            }
            Arc::clone(cells.entry(key.clone()).or_default())
        };
        cell.get_or_try_init(|| async move {
            tokio::task::spawn_blocking(move || derive(&key))
                .await
                .map_err(|e| async_snmp::Error::Config(e.to_string().into()).boxed())?
        })
        .await
        .cloned()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.cells.lock().unwrap().len()
    }
}

fn derive(key: &Key) -> Result<MasterKeys, Box<async_snmp::Error>> {
    let (auth, auth_password, privacy) = key;
    let crypto = |e: async_snmp::v3::CryptoError| async_snmp::Error::Config(e.to_string().into());
    let mut keys =
        MasterKeys::new(convert::auth(*auth), auth_password.expose().as_bytes()).map_err(crypto)?;
    if let Some((protocol, password)) = privacy {
        keys = keys
            .with_privacy(convert::privacy(*protocol), password.expose().as_bytes())
            .map_err(crypto)?;
    }
    Ok(keys)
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
