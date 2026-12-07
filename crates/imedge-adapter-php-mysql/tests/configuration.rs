//! The configuration source of the MySQL adapter (API-hub-link-drops-deleted-nodes §8,
//! DAT-mysql-mode-ends-with-rest §3), against a MariaDB server of the test whose central schema
//! is built from its description, with the rows Icinga Web 2 writes: each node of two tenants and
//! of the default tenant receives, through the selection of the application crate, only its own
//! targets whose lifecycle enables monitoring or discovery, and only the credentials they and its
//! discovery candidates use; a target of another tenant is withheld with a reason that names no
//! secret; and the source reads no secret of a credential of another tenant at all.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::{IpAddr, SocketAddr};

use imedge_adapter_php_mysql::testing::{
    CredentialRow, LIFECYCLES, MariaDb, TargetRow, classification, hex, node, tenant,
};
use imedge_adapter_php_mysql::{MysqlInventory, Process};
use imedge_app::distribution::{
    Assignment, ConfigurationSource, Credential, NodeConfiguration, Withheld, select,
};
use imedge_app::inventory::Health;
use uuid::Uuid;

const ACME: Uuid = Uuid::from_u128(0xac00_0000_0000_4000_8000_0000_0000_00a1);
const BETA: Uuid = Uuid::from_u128(0xbe00_0000_0000_4000_8000_0000_0000_00b1);
const NODE_A: Uuid = Uuid::from_u128(0xe1a0_0000_0000_4000_8000_0000_0000_00a1);
const NODE_B: Uuid = Uuid::from_u128(0xe1b0_0000_0000_4000_8000_0000_0000_00b1);
const NODE_D: Uuid = Uuid::from_u128(0xe1d0_0000_0000_4000_8000_0000_0000_00d1);
const NOT_REGISTERED: Uuid = Uuid::from_u128(0xe1f0_0000_0000_4000_8000_0000_0000_00f1);

/// The credentials, by owner: acme's SNMPv3, beta's v2c and v1, and the default tenant's v2c.
const CRED_A: Uuid = Uuid::from_u128(0xc0a);
const CRED_B: Uuid = Uuid::from_u128(0xc0b);
const CRED_B1: Uuid = Uuid::from_u128(0xc0b1);
const CRED_D: Uuid = Uuid::from_u128(0xc0d);

/// Every secret of the credentials of the test.
const SECRETS: [&str; 5] = [
    "acme-auth-passphrase-of-the-source",
    "acme-priv-passphrase-of-the-source",
    "beta-community-of-the-source",
    "beta-v1-community-of-the-source",
    "default-community-of-the-source",
];

fn lifecycle(label: &str) -> Uuid {
    LIFECYCLES.iter().find(|l| l.0 == label).unwrap().1
}

fn target(n: u128, tenant: Option<Uuid>, node: Uuid, credential: Uuid, at: (&str, &str)) -> String {
    TargetRow {
        uuid: Uuid::from_u128(0x7a00 + n),
        tenant,
        node,
        credential,
        lifecycle: lifecycle(at.0),
        address: at.1.parse::<SocketAddr>().unwrap(),
    }
    .insert()
}

/// The rows Icinga Web 2 writes for two tenants and the default tenant: a node of each, and the
/// targets, credentials, and a discovery candidate the cases of this file need.
fn rows() -> String {
    let mut sql = classification();
    sql += &tenant(ACME, "acme");
    sql += &tenant(BETA, "beta");
    sql += &node(NODE_A, Some(ACME), "edge-a");
    sql += &node(NODE_B, Some(BETA), "edge-b");
    sql += &node(NODE_D, None, "edge-d");
    let credentials = [
        CredentialRow {
            uuid: CRED_A,
            tenant: Some(ACME),
            name: "acme-v3",
            version: "3",
            security_name: "monitor",
            level: "authPriv",
            auth: Some(("sha256", SECRETS[0])),
            privacy: Some(("aes128", SECRETS[1])),
        },
        CredentialRow {
            uuid: CRED_B,
            tenant: Some(BETA),
            name: "beta-v2c",
            version: "2c",
            security_name: SECRETS[2],
            level: "noAuthNoPriv",
            auth: None,
            privacy: None,
        },
        CredentialRow {
            uuid: CRED_B1,
            tenant: Some(BETA),
            name: "beta-v1",
            version: "1",
            security_name: SECRETS[3],
            level: "noAuthNoPriv",
            auth: None,
            privacy: None,
        },
        CredentialRow {
            uuid: CRED_D,
            tenant: None,
            name: "public",
            version: "2c",
            security_name: SECRETS[4],
            level: "noAuthNoPriv",
            auth: None,
            privacy: None,
        },
    ];
    for credential in &credentials {
        sql += &credential.insert();
    }
    let (a, b, d) = (Some(ACME), Some(BETA), None);
    let business = "Business as usual";
    for row in [
        // acme's node: its own target, its own target in Acquisition and in Deployment, a target
        // of beta, and one of the default tenant.
        target(1, a, NODE_A, CRED_A, (business, "192.0.2.11:161")),
        target(2, a, NODE_A, CRED_A, ("Acquisition", "192.0.2.12:161")),
        target(3, a, NODE_A, CRED_A, ("Deployment", "192.0.2.10:1161")),
        target(4, b, NODE_A, CRED_B, (business, "192.0.2.14:161")),
        target(5, d, NODE_A, CRED_D, (business, "192.0.2.15:161")),
        target(6, a, NODE_A, CRED_A, ("Retirement", "192.0.2.16:161")),
        // beta's node: its own target on IPv6, and one in Maintenance.
        target(7, b, NODE_B, CRED_B, (business, "[2001:db8::7]:161")),
        target(8, b, NODE_B, CRED_B, ("Maintenance", "192.0.2.8:161")),
        // the default tenant's node: its own target, one of no tenant with acme's credential,
        // and one of acme.
        target(9, d, NODE_D, CRED_D, (business, "192.0.2.9:161")),
        target(10, d, NODE_D, CRED_A, (business, "192.0.2.20:161")),
        target(11, a, NODE_D, CRED_A, (business, "192.0.2.21:161")),
    ] {
        sql += &row;
    }
    sql += &format!(
        "INSERT INTO snmp_target_health VALUES ({}, 'reachable'), ({}, 'failing');\n",
        hex(Some(Uuid::from_u128(0x7a07))),
        hex(Some(Uuid::from_u128(0x7a08)))
    );
    // beta's discovery rule and the candidate it found with beta's credential of v1.
    sql += &format!(
        "INSERT INTO snmp_discovery_rule VALUES ({rule}, {beta}, {cred}, 'beta sweep', \
         'Sweep', '{{}}');\n\
         INSERT INTO snmp_discovery_candidate VALUES ({candidate}, {beta}, {rule}, {node}, \
         {cred}, INET6_ATON('::ffff:192.0.2.30'), 161, 'reachable', NULL, NULL);\n",
        rule = hex(Some(Uuid::from_u128(0xd0))),
        beta = hex(Some(BETA)),
        cred = hex(Some(CRED_B1)),
        candidate = hex(Some(Uuid::from_u128(0xdc1))),
        node = hex(Some(NODE_B)),
    );
    // A candidate of beta at acme's node, found with acme's credential: its own tenant withholds
    // it, though its credential is the node's tenant's.
    sql += &format!(
        "INSERT INTO snmp_discovery_candidate VALUES ({candidate}, {beta}, {rule}, {node}, \
         {cred}, INET6_ATON('::ffff:192.0.2.31'), 161, 'reachable', NULL, NULL);\n",
        rule = hex(Some(Uuid::from_u128(0xd0))),
        beta = hex(Some(BETA)),
        cred = hex(Some(CRED_A)),
        candidate = hex(Some(Uuid::from_u128(0xdc2))),
        node = hex(Some(NODE_A)),
    );
    sql
}

/// The central database `name` at `version` on `db`, with [`rows`], opened by the adapter on a
/// thread of its own, since the adapter blocks on a runtime of its own.
fn opened(db: &MariaDb, name: &str, version: u16) -> MysqlInventory {
    db.central_database(name, version, version == 14);
    db.sql(Some(name), &rows());
    let database = db.database(name);
    std::thread::spawn(move || {
        MysqlInventory::open(
            &database,
            &Process {
                host: "hub-host".into(),
                user: "imedge-hub".into(),
                pid: 4242,
                path: "/usr/bin/imedge-hub".into(),
                real_path: "/usr/bin/imedge-hub".into(),
                systemd: false,
                program: "imedge-hub 0.1.0".into(),
            },
            Box::new(|_| {}),
        )
    })
    .join()
    .unwrap()
    .unwrap()
}

/// What the source reads of `node`, which it knows.
fn read(inventory: &MysqlInventory, node: Uuid) -> NodeConfiguration {
    inventory.configuration(node).unwrap().unwrap()
}

fn targets(assignment: &Assignment) -> Vec<u128> {
    assignment
        .targets
        .iter()
        .map(|t| t.uuid.as_u128())
        .collect()
}

fn credentials(assignment: &Assignment) -> Vec<Uuid> {
    assignment.credentials.iter().map(|c| c.uuid).collect()
}

fn withheld(withheld: &[Withheld]) -> Vec<(u128, &str)> {
    withheld
        .iter()
        .map(|w| (w.id.as_u128(), w.reason.as_str()))
        .collect()
}

/// The secrets of `credential` in plain text.
fn secrets(credential: &Credential) -> Vec<String> {
    credential
        .secrets()
        .into_iter()
        .filter_map(|(_, secret)| secret.map(|s| s.expose().to_owned()))
        .collect()
}

/// Which secret of the test `text` holds, if any.
fn holds_a_secret(text: &str) -> Option<&'static str> {
    SECRETS.into_iter().find(|s| text.contains(s))
}

// Criteria 1, 2, 3, and 4 of ticket 18 of the hub, as the source and the selection decide them:
// the node of acme receives its target of a monitoring lifecycle and its target in Deployment,
// ordered by address, with acme's credential and its secrets; not its targets in Acquisition and
// Retirement; and the targets of beta and of the default tenant assigned to it are withheld with
// the reason, which names no secret, and so is a discovery candidate of beta found at it with
// acme's credential. The node of beta receives its target on IPv6 with its health,
// its target in Maintenance, and the credential of its discovery candidate. The node of the
// default tenant receives only what has no tenant: a target of no tenant whose credential is
// acme's is withheld, and so is a target of acme.
// Verifies: API-hub-link-drops-deleted-nodes, DAT-mysql-mode-ends-with-rest, G-9, Q-4
#[test]
fn each_node_receives_its_own_targets_and_the_credentials_they_use() {
    let Some(db) = MariaDb::start("configuration") else {
        return;
    };
    let inventory = opened(&db, "imedge", 15);
    acme_receives_its_own(&inventory);
    beta_receives_its_own(&inventory);
    the_default_tenant_receives_what_has_no_tenant(&inventory);
    assert!(inventory.configuration(NOT_REGISTERED).unwrap().is_none());
}

/// The node of acme in [`each_node_receives_its_own_targets_and_the_credentials_they_use`].
fn acme_receives_its_own(inventory: &MysqlInventory) {
    let (a, held_a) = select(read(inventory, NODE_A));
    assert_eq!(a.tenant, Some(ACME));
    assert_eq!(targets(&a), [0x7a03, 0x7a01], "by address");
    assert_eq!(a.targets[0].port, 1161);
    assert_eq!(
        a.targets[1].address,
        "192.0.2.11".parse::<IpAddr>().unwrap()
    );
    assert_eq!(credentials(&a), [CRED_A]);
    let acme = &a.credentials[0];
    assert_eq!(
        (acme.snmp_version.as_str(), acme.security_level.as_str()),
        ("3", "authPriv")
    );
    assert_eq!(acme.user.as_deref(), Some("monitor"));
    assert_eq!(
        (acme.auth_protocol.as_deref(), acme.priv_protocol.as_deref()),
        (Some("sha256"), Some("aes128"))
    );
    assert_eq!(acme.community, None, "the user of v3 is no community");
    assert_eq!(secrets(acme), SECRETS[..2]);
    imedge_app::distribution::polled_credential(acme).unwrap();
    let reasons = withheld(&held_a);
    assert_eq!(
        reasons.iter().map(|w| w.0).collect::<Vec<_>>(),
        [0x7a04, 0x7a05, 0xdc2]
    );
    // The target's own tenant decides first, before its credential's.
    assert!(
        reasons[0]
            .1
            .starts_with(&format!("it belongs to the tenant {BETA}")),
        "{reasons:?}"
    );
    assert!(
        reasons[1].1.starts_with("it belongs to the default tenant"),
        "{reasons:?}"
    );
    assert_eq!(held_a[2].kind, "discovery-candidate");
    assert!(
        reasons[2]
            .1
            .starts_with(&format!("it belongs to the tenant {BETA}")),
        "{reasons:?}"
    );
    assert_eq!(holds_a_secret(&format!("{held_a:?}")), None);
}

/// The node of beta in [`each_node_receives_its_own_targets_and_the_credentials_they_use`].
fn beta_receives_its_own(inventory: &MysqlInventory) {
    let (b, held_b) = select(read(inventory, NODE_B));
    assert_eq!(targets(&b), [0x7a08, 0x7a07], "IPv4 before IPv6");
    assert_eq!(
        b.targets[1].address,
        "2001:db8::7".parse::<IpAddr>().unwrap()
    );
    assert_eq!(
        (b.targets[0].health, b.targets[1].health),
        (Health::Failing, Health::Reachable)
    );
    assert_eq!(credentials(&b), [CRED_B, CRED_B1], "the candidate's too");
    assert_eq!(
        b.credentials[0].community.as_ref().map(|s| s.expose()),
        Some(SECRETS[2])
    );
    assert_eq!(b.credentials[0].user, None);
    assert!(held_b.is_empty(), "{held_b:?}");
}

/// The node of the default tenant in
/// [`each_node_receives_its_own_targets_and_the_credentials_they_use`].
fn the_default_tenant_receives_what_has_no_tenant(inventory: &MysqlInventory) {
    let (d, held_d) = select(read(inventory, NODE_D));
    assert_eq!(d.tenant, None);
    assert_eq!(targets(&d), [0x7a09]);
    assert_eq!(credentials(&d), [CRED_D]);
    assert_eq!(secrets(&d.credentials[0]), SECRETS[4..]);
    let reasons = withheld(&held_d);
    assert_eq!(
        reasons.iter().map(|w| w.0).collect::<Vec<_>>(),
        [0x7a0a, 0x7a0b]
    );
    assert!(reasons[0].1.contains(&format!(
        "its credential {CRED_A} belongs to the tenant {ACME}"
    )));
    assert!(
        reasons[1]
            .1
            .starts_with(&format!("it belongs to the tenant {ACME}")),
        "{reasons:?}"
    );
    assert_eq!(holds_a_secret(&format!("{held_d:?}")), None);
}

// Criterion 2 of ticket 18 of the hub, past the selection: the source reads the secrets of a
// credential of the node's tenant alone, so that the plain text of another tenant's credential,
// which a target of that tenant assigned to the node names, never passes through the hub's
// memory; the default tenant's credential is another tenant's for a node of a tenant, and acme's
// for the node of the default tenant.
// Verifies: API-hub-link-drops-deleted-nodes, Q-4
#[test]
fn the_source_reads_no_secret_of_a_credential_of_another_tenant() {
    let Some(db) = MariaDb::start("configuration-secrets") else {
        return;
    };
    let inventory = opened(&db, "imedge", 15);
    for (node, foreign) in [(NODE_A, [CRED_B, CRED_D]), (NODE_D, [CRED_A, CRED_A])] {
        let read = read(&inventory, node);
        for uuid in foreign {
            let credential = read
                .credentials
                .iter()
                .find(|c| c.credential.uuid == uuid)
                .unwrap_or_else(|| panic!("{uuid} is read for {node}"));
            assert_ne!(credential.tenant, read.tenant);
            assert!(secrets(&credential.credential).is_empty(), "{uuid}");
            assert_eq!(credential.credential.user, None, "{uuid}");
        }
    }
}

// Criterion 6 of ticket 18 of the hub at the source: the credential of a tenant is read with its
// tenant from the column of migration 15, which a database at version 14 created from the full
// schema holds as well (`schema/php-hub/central-schema.md`, *Findings* 1), so the node of acme
// receives it at either version.
// Verifies: DAT-mysql-mode-ends-with-rest, G-9
#[test]
fn a_credential_of_a_tenant_reaches_its_node_at_versions_14_and_15() {
    let Some(db) = MariaDb::start("configuration-versions") else {
        return;
    };
    for version in [14, 15] {
        let name = format!("imedge_{version}");
        let inventory = opened(&db, &name, version);
        assert_eq!(inventory.schema_version(), version);
        let (a, _) = select(read(&inventory, NODE_A));
        assert_eq!(credentials(&a), [CRED_A], "version {version}");
        assert_eq!(
            secrets(&a.credentials[0]),
            SECRETS[..2],
            "version {version}"
        );
        inventory.stop();
    }
}
