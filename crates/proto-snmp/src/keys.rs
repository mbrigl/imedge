//! The key cache: the master keys of each SNMPv3 credential, derived once. The password-to-key
//! algorithm of RFC 3414 hashes a megabyte per password. A client then localizes the master keys
//! to the engine of its target: a few dozen bytes for most protocols, but for AES-192C, AES-256C,
//! and 3DES with a short hash the key extension of Reeder runs the expansion of a megabyte again
//! per step. The client cache (`clients`) keeps the client, so that this happens once per target.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_snmp::MasterKeys;
use tokio::sync::OnceCell;

use crate::convert;
use crate::lock;
use crate::words::{AuthProtocol, PrivProtocol, Secret, Security};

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
            let mut cells = lock(&self.cells);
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

    /// How many credentials the cache holds; a hook for tests, which only the feature `testing`
    /// brings.
    #[cfg(feature = "testing")]
    pub fn held(&self) -> usize {
        lock(&self.cells).len()
    }
}

pub fn derive(key: &Key) -> Result<MasterKeys, Box<async_snmp::Error>> {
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
