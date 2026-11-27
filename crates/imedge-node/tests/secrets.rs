//! The credentials the hub hands a node stay out of the state store's file (Q-4): the node keeps
//! them in memory alone, while the targets, their records, and their pinned variants go to the
//! file.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::sync::Arc;

use imedge_adapter_store::RedbStateStore;
use imedge_app::Identities;
use imedge_app::inventory::Health;
use imedge_app::ports::StateStore;
use imedge_app::snmp::{AuthProtocol, PrivProtocol, Secret, Security, SnmpCredential};
use imedge_app::targets::{KnownTarget, KnownTargets, NamedCredential};
use imedge_domain::{FieldValue, InventoryRecord, RecordUpdate};
use uuid::Uuid;

const COMMUNITY: &str = "c0mmunity-of-the-hub";
const AUTH: &str = "auth-passphrase-of-the-hub";
const PRIVACY: &str = "priv-passphrase-of-the-hub";

// Ticket 12, criterion 9.
// Verifies: Q-4
#[test]
fn the_credentials_of_the_hub_are_not_in_the_state_store_file() {
    let dir = std::env::temp_dir().join(format!("imedge-secrets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("state.redb");
    let target = Uuid::from_u128(0x7a);
    {
        let store: Arc<dyn StateStore> = Arc::new(RedbStateStore::open(&path).unwrap());
        let known = KnownTargets::new(store.clone(), Identities::default());
        let v3 = SnmpCredential::v3(
            "monitor",
            Security::AuthPriv {
                auth: AuthProtocol::Sha256,
                auth_password: Secret::new(AUTH),
                privacy: PrivProtocol::Aes128,
                priv_password: Secret::new(PRIVACY),
            },
        )
        .unwrap();
        known.set_credentials(vec![
            NamedCredential {
                uuid: Uuid::from_u128(1),
                name: "public".into(),
                credential: Arc::new(SnmpCredential::V2c {
                    community: Secret::new(COMMUNITY),
                }),
            },
            NamedCredential {
                uuid: Uuid::from_u128(2),
                name: "secure".into(),
                credential: Arc::new(v3),
            },
        ]);
        known
            .set_targets(vec![KnownTarget {
                uuid: target,
                target: "192.0.2.1:161".parse().unwrap(),
                credential: Uuid::from_u128(2),
                health: Health::Pending,
            }])
            .unwrap();
        store
            .apply(&RecordUpdate {
                target,
                scenario: Uuid::from_u128(9),
                records: vec![InventoryRecord {
                    kind: "system".into(),
                    key: Vec::new(),
                    fields: vec![("name".into(), FieldValue::Text("sw1".into()))],
                }],
                complete: Vec::new(),
                removed: Vec::new(),
            })
            .unwrap();
        store
            .pin_variants(target, &["interface-traffic".to_owned()])
            .unwrap();
        let held = format!("{:?}", known.with_credentials());
        for secret in [COMMUNITY, AUTH, PRIVACY] {
            assert!(!held.contains(secret), "{held}");
        }
    }
    let file = std::fs::read(&path).unwrap();
    assert!(
        file.windows(3).any(|w| w == b"sw1"),
        "the file holds the records"
    );
    for secret in [COMMUNITY, AUTH, PRIVACY] {
        assert!(
            !file.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "{secret} is in the state store's file"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
