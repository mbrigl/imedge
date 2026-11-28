//! The methods of the namespace `snmp` on a real local socket, held to the compatibility contract:
//! a device at the fixture's address answers through a fake SNMP port, and three responders
//! answer a fake sweep of discovery, as the contract's fixture has them.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use imedge_adapter_compat::CompatRpc;
use imedge_app::Identities;
use imedge_app::discovery::{Discovery, PHP_PACING};
use imedge_app::inventory::{Health, Inventory};
use imedge_app::management::{
    ManagementError, MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Summary,
};
use imedge_app::node::{NodeInfo, NodeManagement};
use imedge_app::ports::{
    Answered, DiscoveryPort, MetricStoreManagement, Pacing, SnmpPort, StateStore, Sweep,
    SweepAddress, SweepProgress, SweepState,
};
use imedge_app::snmp::{
    Oid, Secret, SnmpCredential, SnmpError, SnmpOperation, SnmpResult, SnmpTarget, SnmpValue,
    VarBind,
};
use imedge_app::snmp_management::SnmpManagement;
use imedge_app::targets::{KnownTarget, KnownTargets, NamedCredential};
use imedge_contract_tests::case::{Suite, default_dir};
use imedge_contract_tests::run;
use imedge_domain::{
    AllowedNetworks, Change, Fields, InventoryRecord, NodeIdentity, NodeRole, RecordUpdate,
    StreamPosition,
};
use serde_json::Value;
use uuid::Uuid;

const NODE: Uuid = Uuid::from_u128(0x10);
const CREDENTIAL: Uuid = Uuid::from_u128(0x11);
const DEVICE: Uuid = Uuid::from_u128(0x12);
const SILENT: Uuid = Uuid::from_u128(0x13);
const DEVICE_ADDRESS: &str = "127.0.0.1:26101";
const SILENT_ADDRESS: &str = "127.0.0.1:26199";

/// A node without metric stores.
struct NoStores;

fn none<T>() -> Result<T, ManagementError> {
    Err(ManagementError::Refused("no metric store".into()))
}

impl MetricStoreManagement for NoStores {
    fn stores(&self) -> Vec<MetricStoreInfo> {
        Vec::new()
    }
    fn flush(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
        none()
    }
    fn forget(&self, _: Uuid, _: &str) -> Result<bool, ManagementError> {
        none()
    }
    fn delete(&self, _: Uuid, _: &str) -> Result<(), ManagementError> {
        none()
    }
    fn pending(&self, _: Uuid, _: &str) -> Result<Vec<String>, ManagementError> {
        none()
    }
    fn first(&self, _: Uuid, _: &str, _: u32) -> Result<i64, ManagementError> {
        none()
    }
    fn last(&self, _: Uuid, _: &str) -> Result<i64, ManagementError> {
        none()
    }
    fn graph(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
        none()
    }
    fn export(&self, _: Uuid, _: &str) -> Result<RrdtoolOutput, ManagementError> {
        none()
    }
    fn summarize(
        &self,
        _: Uuid,
        _: &[String],
        _: &[String],
        _: i64,
        _: i64,
    ) -> Result<Vec<Summary>, ManagementError> {
        none()
    }
    fn schedule_deletion(&self, _: Uuid, _: Vec<RrdFileEntry>) -> Result<(), ManagementError> {
        none()
    }
    fn scheduled_deletions(&self, _: Uuid) -> Result<Vec<RrdFileEntry>, ManagementError> {
        none()
    }
}

/// A state store that holds nothing.
struct NoRecords;

impl StateStore for NoRecords {
    fn apply(&self, _: &RecordUpdate) -> io::Result<Vec<Change>> {
        Ok(Vec::new())
    }
    fn after(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
        Ok(Vec::new())
    }
    fn before(&self, _: StreamPosition, _: usize) -> io::Result<Vec<Change>> {
        Ok(Vec::new())
    }
    fn record(&self, _: Uuid, _: &str, _: Uuid, _: &Fields) -> io::Result<Option<InventoryRecord>> {
        Ok(None)
    }
    fn start_above(&self, _: StreamPosition) -> io::Result<()> {
        Ok(())
    }
    fn horizon(&self) -> io::Result<StreamPosition> {
        Ok(StreamPosition::ZERO)
    }
    fn forget_target(&self, _: Uuid) -> io::Result<Vec<Change>> {
        Ok(Vec::new())
    }
}

/// The device of the fixture: the system group and the host's uptime, as snmpsim serves the
/// sample data; every other address is silent. It counts the targets it was asked.
struct Device(BTreeMap<Vec<u32>, SnmpValue>, Arc<AtomicUsize>);

fn arcs(text: &str) -> Vec<u32> {
    text.split('.').map(|a| a.parse().unwrap()).collect()
}

impl Device {
    fn new() -> Self {
        let text = |t: &str| SnmpValue::OctetString(t.as_bytes().to_vec());
        let objects = [
            ("1.3.6.1.2.1.1.1.0", text("Linux sw1")),
            (
                "1.3.6.1.2.1.1.2.0",
                SnmpValue::ObjectIdentifier(Oid::new(arcs("1.3.6.1.4.1.8072.3.2.10"))),
            ),
            ("1.3.6.1.2.1.1.4.0", text("ops")),
            ("1.3.6.1.2.1.1.5.0", text("sw1")),
            ("1.3.6.1.2.1.1.6.0", text("rack 1")),
            ("1.3.6.1.2.1.1.7.0", SnmpValue::Integer(72)),
            ("1.3.6.1.2.1.17.1.1.0", text("\u{0}\u{1}")),
            ("1.3.6.1.2.1.25.1.1.0", SnmpValue::TimeTicks(4711)),
            ("1.3.6.1.6.3.10.2.1.1.0", text("engine")),
            ("1.3.6.1.6.3.10.2.1.2.0", SnmpValue::Integer(3)),
            ("1.3.6.1.6.3.10.2.1.4.0", SnmpValue::Integer(1500)),
        ];
        Device(
            objects.into_iter().map(|(o, v)| (arcs(o), v)).collect(),
            Arc::default(),
        )
    }

    fn answer(&self, operation: &SnmpOperation) -> SnmpResult {
        let bind = |oid: &[u32], value: &SnmpValue| VarBind {
            oid: Oid::new(oid.to_vec()),
            value: value.clone(),
        };
        Ok(match operation {
            SnmpOperation::Get(oids) => oids
                .iter()
                .map(|o| {
                    bind(
                        o.arcs(),
                        self.0.get(o.arcs()).unwrap_or(&SnmpValue::NoSuchObject),
                    )
                })
                .collect(),
            SnmpOperation::Walk(root) => self
                .0
                .iter()
                .filter(|(o, _)| o.starts_with(root.arcs()))
                .map(|(o, v)| bind(o, v))
                .collect(),
            SnmpOperation::GetBulk {
                max_repetitions,
                oids,
                ..
            } => self
                .0
                .iter()
                .filter(|(o, _)| o.as_slice() > oids[0].arcs())
                .take(*max_repetitions as usize)
                .map(|(o, v)| bind(o, v))
                .collect(),
            _ => Vec::new(),
        })
    }
}

impl SnmpPort for Device {
    fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
        self.1.fetch_add(targets.len(), Ordering::Relaxed);
        targets
            .iter()
            .map(|t| {
                if t.address.to_string() == DEVICE_ADDRESS {
                    self.answer(operation)
                } else {
                    Err(SnmpError::Timeout { target: t.address })
                }
            })
            .collect()
    }
    fn stop(&self) {}
}

/// A sweep that hears the three responders of the fixture, 127.203.0.1-3, at once. It counts
/// the sweeps it started.
#[derive(Default)]
struct Responders(AtomicUsize);

struct Done(u64);

impl Sweep for Done {
    fn id(&self) -> u32 {
        33_901
    }
    fn progress(&self) -> SweepProgress {
        SweepProgress {
            state: SweepState::Finished,
            started_ms: Some(1_795_293_488_533),
            ended_ms: Some(1_795_293_498_535),
            duration_ms: 10_002,
            sent: self.0,
            bytes: 534,
        }
    }
    fn stop(&self) -> bool {
        false
    }
}

impl DiscoveryPort for Responders {
    fn sweep(
        &self,
        _: &Secret,
        addresses: Box<dyn Iterator<Item = SweepAddress> + Send>,
        pacing: Pacing,
        answered: Answered,
    ) -> io::Result<Arc<dyn Sweep>> {
        self.0.fetch_add(1, Ordering::Relaxed);
        let mut sent = 0;
        for address in addresses.filter_map(Result::unwrap) {
            sent += 1;
            let address: IpAddr = address;
            let name = VarBind {
                oid: Oid::new(arcs("1.3.6.1.2.1.1.5.0")),
                value: SnmpValue::OctetString(b"sw1".to_vec()),
            };
            answered(SocketAddr::new(address, pacing.port), vec![name]);
        }
        Ok(Arc::new(Done(sent)))
    }
}

/// The compat RPC of the fixture's node, with what each triggered scenario names.
fn rpc(triggered: Arc<Mutex<Vec<String>>>) -> CompatRpc {
    rpc_allowing(triggered, AllowedNetworks::Every, &Asked::default())
}

/// What the fixture's node sent: the targets its SNMP port was asked, and the sweeps it started.
#[derive(Default)]
struct Asked {
    targets: Arc<AtomicUsize>,
    sweeps: Arc<Responders>,
}

/// The compat RPC of the fixture's node, sending a credential only inside `allowed`, counting
/// what it sends into `asked`.
fn rpc_allowing(
    triggered: Arc<Mutex<Vec<String>>>,
    allowed: AllowedNetworks,
    asked: &Asked,
) -> CompatRpc {
    let info = NodeInfo {
        identity: NodeIdentity {
            uuid: NODE,
            name: "edge-1".into(),
        },
        host: "edge-1.example.com".into(),
        role: NodeRole::Edge,
        listeners: Vec::new(),
        connections: Vec::new(),
    };
    let node = Arc::new(NodeManagement::new(
        Arc::new(info),
        Arc::new(NoStores),
        None,
    ));
    let store: Arc<dyn StateStore> = Arc::new(NoRecords);
    let identities = Identities::default();
    let known = Arc::new(KnownTargets::new(store.clone(), identities.clone()).allowing(allowed));
    known.set_credentials(vec![NamedCredential {
        uuid: CREDENTIAL,
        name: "public".into(),
        credential: Arc::new(SnmpCredential::V2c {
            community: Secret::new("public"),
        }),
    }]);
    let target = |uuid, address: &str| KnownTarget {
        uuid,
        target: address.parse().unwrap(),
        credential: CREDENTIAL,
        health: Health::Pending,
    };
    known
        .set_targets(vec![
            target(DEVICE, DEVICE_ADDRESS),
            target(SILENT, SILENT_ADDRESS),
        ])
        .unwrap();
    let inventory = Arc::new(Inventory::new(store, identities));
    let mut device = Device::new();
    device.1 = asked.targets.clone();
    let snmp = SnmpManagement::new(
        known.clone(),
        inventory,
        Arc::new(device),
        Box::new(move |scenario, target, _| {
            triggered
                .lock()
                .unwrap()
                .push(format!("{} {}", scenario.name, target.uuid));
        }),
    );
    let discovery = Discovery::new(asked.sweeps.clone(), known, PHP_PACING);
    CompatRpc::new(node)
        .with_snmp(Arc::new(snmp))
        .with_discovery(Arc::new(discovery))
}

/// Serves `rpc` on a socket of its own, named by `name`, while `test` runs.
fn serving(rpc: CompatRpc, name: &str, test: impl FnOnce(&PathBuf)) {
    let dir =
        std::env::temp_dir().join(format!("imedge-compat-snmp-{name}-{}", std::process::id()));
    let socket = dir.join("node.sock");
    let rpc = Arc::new(rpc);
    let stop = AtomicBool::new(false);
    thread::scope(|s| {
        let server = s.spawn(|| rpc.clone().serve(&socket, &stop));
        while !socket.exists() {
            thread::sleep(Duration::from_millis(10));
        }
        test(&socket);
        stop.store(true, Ordering::Release);
        server.join().unwrap().unwrap();
    });
    let _ = std::fs::remove_dir_all(&dir);
}

// Ticket 12, criterion 1: every case of the namespace `snmp` passes, the fixed defects of the
// PHP node by their deviations.
// Verifies: API-icinga-via-compat-adapter, API-mixed-operation-compatible
#[test]
fn every_snmp_case_passes_as_the_compatibility_contract_records() {
    let suite = Suite::load(&default_dir())
        .unwrap()
        .only(&["snmp.".to_owned()]);
    let methods: std::collections::BTreeSet<&str> =
        suite.cases.iter().map(|c| c.method.as_str()).collect();
    assert_eq!(methods.len(), 12, "{methods:?}");
    let triggered = Arc::new(Mutex::new(Vec::new()));
    let fixture: BTreeMap<String, Value> = [
        ("node", NODE.to_string()),
        ("credential", CREDENTIAL.to_string()),
        ("device", DEVICE.to_string()),
        ("silent", SILENT.to_string()),
        ("deviceAddress", DEVICE_ADDRESS.to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), Value::String(v)))
    .collect();
    let mut outcomes = Vec::new();
    serving(rpc(triggered.clone()), "contract", |socket| {
        outcomes = run::run(socket, &suite, &fixture);
    });
    let failed: Vec<_> = outcomes.iter().filter(|o| !o.failures.is_empty()).collect();
    assert!(failed.is_empty(), "{failed:#?}");
    assert_eq!(outcomes.len(), suite.cases.len());
    assert_eq!(
        *triggered.lock().unwrap(),
        [format!("system-info {DEVICE}")]
    );
}

// Ticket 05 of mesh-hardening, criterion 4 over the compat socket: with allowed networks that
// hold none of the fixture's addresses, a walk, a scenario, a triggered scenario, and a discovery
// job of them are refused with the node's own code and the reason, before any request; without
// allowed networks they are answered as the contract records (the test above).
// Verifies: Q-4, API-icinga-via-compat-adapter
#[test]
fn a_call_outside_the_allowed_networks_is_refused_over_the_socket() {
    let allowed = AllowedNetworks::only(vec![
        "10.0.0.0/8".parse().unwrap(),
        "2001:db8::/32".parse().unwrap(),
    ])
    .unwrap();
    let asked = Asked::default();
    let triggered = Arc::new(Mutex::new(Vec::new()));
    let rpc = rpc_allowing(triggered.clone(), allowed, &asked);
    let calls = [
        (
            "snmp.walk",
            serde_json::json!([CREDENTIAL.to_string(), DEVICE_ADDRESS, "1.3.6.1.2.1.1"]),
            "127.0.0.1 lies outside the networks the node may send a credential to",
        ),
        (
            "snmp.scenario",
            serde_json::json!([CREDENTIAL.to_string(), DEVICE_ADDRESS, "sysInfo"]),
            "127.0.0.1 lies outside the networks the node may send a credential to",
        ),
        (
            "snmp.triggerScenario",
            serde_json::json!(["sysInfo", DEVICE.to_string()]),
            "127.0.0.1 lies outside the networks the node may send a credential to",
        ),
        (
            "snmp.scanRanges",
            serde_json::json!([
                CREDENTIAL.to_string(),
                imedge_domain::discovery::NEDI_SEED_GENERATOR,
                {"seed": "192.0.2.0-255"}
            ]),
            "No address of the seed lies inside the networks the node may send a credential to",
        ),
    ];
    serving(rpc, "allowed", |socket| {
        for (method, params, reason) in calls {
            let error = imedge_adapter_compat::client::call(socket, method, params, None)
                .unwrap()
                .unwrap_err();
            assert_eq!(
                (error.code, error.message.as_str()),
                (imedge_wire::jsonrpc::ADDRESS_NOT_ALLOWED, reason),
                "{method}"
            );
        }
    });
    assert_eq!(asked.targets.load(Ordering::Relaxed), 0, "no request");
    assert_eq!(asked.sweeps.0.load(Ordering::Relaxed), 0, "no sweep");
    assert!(triggered.lock().unwrap().is_empty());
}
