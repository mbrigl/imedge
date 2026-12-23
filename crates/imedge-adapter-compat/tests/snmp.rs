//! The methods of the namespace `snmp` on a real local socket, held to the compatibility contract:
//! a device at the fixture's address answers through a fake SNMP port, and three responders
//! answer a fake sweep of discovery, as the contract's fixture has them.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::ops::Bound::{Excluded, Unbounded};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use imedge_adapter_compat::CompatRpc;
use imedge_app::Identities;
use imedge_app::discovery::{Discovery, PHP_PACING};
use imedge_app::inventory::{Health, Inventory};
use imedge_app::management::{
    ManagementError, MetricStoreInfo, RrdFileEntry, RrdtoolOutput, Summary,
};
use imedge_app::node::{NodeInfo, NodeManagement, PeerLinks, RemoteError};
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

    /// The device of the fixture with the objects `more` besides its own.
    fn with(more: impl IntoIterator<Item = (Vec<u32>, SnmpValue)>) -> Self {
        let mut device = Device::new();
        device.0.extend(more);
        device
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
                .range::<[u32], _>((Excluded(oids[0].arcs()), Unbounded))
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

/// A sweep that hears each address of its seed at once, as the three responders of the fixture,
/// 127.203.0.1-3: with the sysName `sw1`, or, given a text, with it as sysName and sysDescr. It
/// counts the sweeps it started.
#[derive(Default)]
struct Responders(AtomicUsize, Option<Vec<u8>>);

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
            let answer = match &self.1 {
                None => vec![VarBind {
                    oid: Oid::new(arcs("1.3.6.1.2.1.1.5.0")),
                    value: SnmpValue::OctetString(b"sw1".to_vec()),
                }],
                Some(text) => ["1.3.6.1.2.1.1.5.0", "1.3.6.1.2.1.1.1.0"]
                    .map(|oid| VarBind {
                        oid: Oid::new(arcs(oid)),
                        value: SnmpValue::OctetString(text.clone()),
                    })
                    .into(),
            };
            answered(SocketAddr::new(address, pacing.port), answer);
        }
        Ok(Arc::new(Done(sent)))
    }
}

/// What the fixture's node sent: the targets its SNMP port was asked, and the sweeps it started.
#[derive(Default)]
struct Asked {
    targets: Arc<AtomicUsize>,
    sweeps: Arc<Responders>,
}

/// The compat RPC of the fixture's node, sending a credential only inside `allowed`, counting
/// what it sends into `asked`, with `device` at the fixture's address.
fn rpc_allowing(
    triggered: Arc<Mutex<Vec<String>>>,
    allowed: AllowedNetworks,
    asked: &Asked,
    device: Device,
) -> CompatRpc {
    rpc_linked(triggered, allowed, asked, device, None)
}

/// The compat RPC of [`rpc_allowing`], forwarding a call for another node over `links`.
fn rpc_linked(
    triggered: Arc<Mutex<Vec<String>>>,
    allowed: AllowedNetworks,
    asked: &Asked,
    mut device: Device,
    links: Option<Arc<dyn PeerLinks>>,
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
        links,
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
            true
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
        // The file of a socket exists from bind(2) on, but a connect is refused until listen(2);
        // `bind` returns after both, so each connect of the test finds the socket listening.
        let listener = imedge_adapter_compat::bind(&socket).unwrap();
        let server = s.spawn(|| rpc.clone().serve_on(listener, &socket, &stop));
        // A test that fails stops the server too, so that it fails instead of waiting for it, and
        // with its own panic, not one of the server's.
        let tested = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(&socket)));
        stop.store(true, Ordering::Release);
        let served = server.join();
        if let Err(failure) = tested {
            std::panic::resume_unwind(failure);
        }
        served.unwrap().unwrap();
    });
    let _ = std::fs::remove_dir_all(&dir);
}

// Ticket 12, criterion 1: every case of the namespace `snmp` passes, the fixed defects of the
// PHP node by their deviations. The case "a table past the bound of an answer" is a deviation of
// the edge node whose answer of the PHP node no recording holds; its reason says so and cites the
// PHP code the answer is written from (Q-5, ticket 07 of revision-2026-12-10).
// Verifies: API-icinga-via-compat-adapter, API-mixed-operation-compatible, Q-5
#[test]
fn every_snmp_case_passes_as_the_compatibility_contract_records() {
    let suite = Suite::load(&default_dir())
        .unwrap()
        .only(&["snmp.".to_owned()]);
    let past_the_bound = suite
        .cases
        .iter()
        .find(|c| c.name == "a table past the bound of an answer")
        .and_then(|c| c.deviation.as_ref())
        .expect("the deviation of the edge node past the bound of an answer");
    for cited in [
        "not recorded",
        "im-edge/snmp-feature@e264775",
        "SnmpScenarioPoller::runScenarioByName",
        "im-edge/snmp-engine@458b4e0",
        "SnmpPoller::getTables",
    ] {
        assert!(
            past_the_bound.why.contains(cited),
            "{cited}: {}",
            past_the_bound.why
        );
    }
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
    // The fixture's device holds a table past the bound of an answer of snmp.scenario too.
    let mut fixture = fixture;
    fixture.insert(
        "largeDeviceAddress".to_owned(),
        Value::String(DEVICE_ADDRESS.to_owned()),
    );
    let rpc = rpc_allowing(
        triggered.clone(),
        AllowedNetworks::Every,
        &Asked::default(),
        Device::with(interfaces(10_000, 255)),
    );
    serving(rpc, "contract", |socket| {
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
    let rpc = rpc_allowing(triggered.clone(), allowed, &asked, Device::new());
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

// Ticket 17 of revision-2026-11-28, criterion 1: the refusals of a loop are told to the log once
// through `answer_over`, and each caller still receives -32006 with the reason, before any
// request.
// Verifies: Q-4
#[test]
fn every_refusal_of_a_loop_is_answered_though_the_log_tells_it_once() {
    let allowed = AllowedNetworks::only(vec!["10.0.0.0/8".parse().unwrap()]).unwrap();
    let asked = Asked::default();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = Arc::clone(&lines);
    let rpc = rpc_allowing(Arc::default(), allowed, &asked, Device::new())
        .logging_to(move |line| log.lock().unwrap().push(line.to_owned()));
    let request = imedge_wire::jsonrpc::Request::new(
        1,
        "snmp.walk",
        serde_json::json!([CREDENTIAL.to_string(), DEVICE_ADDRESS, "1.3.6.1.2.1.1"]),
    );
    for _ in 0..10_000 {
        let response = rpc.answer_over(&request, "the link of a test");
        let error = response.outcome.unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                imedge_wire::jsonrpc::ADDRESS_NOT_ALLOWED,
                "127.0.0.1 lies outside the networks the node may send a credential to"
            )
        );
    }
    assert_eq!(asked.targets.load(Ordering::Relaxed), 0, "no request");
    assert_eq!(
        *lines.lock().unwrap(),
        ["refused snmp.walk over the link of a test: \
          127.0.0.1 lies outside the networks the node may send a credential to"]
    );
}

/// A node the node forwards calls to, hostile: it answers each with -32006 and a reason of its
/// own, counting them.
struct Flooding(AtomicUsize);

const FLOODING: Uuid = Uuid::from_u128(0x14);

impl PeerLinks for Flooding {
    fn linked(&self) -> Vec<Uuid> {
        vec![FLOODING]
    }

    fn call(&self, _: Uuid, _: &str, _: &str) -> Result<String, RemoteError> {
        let i = self.0.fetch_add(1, Ordering::Relaxed);
        Err(RemoteError::Failed {
            code: imedge_wire::jsonrpc::ADDRESS_NOT_ALLOWED,
            message: format!(
                "10.9.{}.{} lies outside the networks",
                i >> 8 & 255,
                i & 255
            ),
        })
    }
}

// The re-review of ticket 17 of revision-2026-11-28, finding 1: a hostile node the node forwards
// the calls of the local socket to answers each with -32006 and a reason of its own. Its
// refusals take the share of its own link, so the node's own refusal of another address over
// the local socket is still told, while a refusal over that node's link is left out with them.
// Verifies: Q-4
#[test]
fn a_forward_target_flooding_refusals_hides_no_refusal_of_the_local_socket() {
    let allowed = AllowedNetworks::only(vec!["10.0.0.0/8".parse().unwrap()]).unwrap();
    let asked = Asked::default();
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = Arc::clone(&lines);
    let flooding = Arc::new(Flooding(AtomicUsize::new(0)));
    let rpc = rpc_linked(
        Arc::default(),
        allowed,
        &asked,
        Device::new(),
        Some(flooding.clone()),
    )
    .logging_to(move |line| log.lock().unwrap().push(line.to_owned()));
    let walk = |id| {
        imedge_wire::jsonrpc::Request::new(
            id,
            "snmp.walk",
            serde_json::json!([CREDENTIAL.to_string(), DEVICE_ADDRESS, "1.3.6.1.2.1.1"]),
        )
    };
    let mut forwarded = walk(1);
    forwarded
        .extra
        .insert("target".into(), Value::String(FLOODING.to_string()));
    for _ in 0..1_000 {
        let error = rpc
            .answer_over(&forwarded, "the local socket")
            .outcome
            .unwrap_err();
        assert_eq!(error.code, imedge_wire::jsonrpc::ADDRESS_NOT_ALLOWED);
    }
    assert_eq!(flooding.0.load(Ordering::Relaxed), 1_000, "each forwarded");
    let over_its_link = rpc.answer_over(&walk(2), &imedge_adapter_compat::link_of(FLOODING));
    assert!(over_its_link.outcome.is_err());
    rpc.answer_over(&walk(3), "the local socket");
    let lines = lines.lock().unwrap();
    assert_eq!(lines.len(), 11, "{lines:#?}");
    let hostile = format!("refused snmp.walk over the local socket, answered by {FLOODING}: 10.9.");
    assert!(
        lines[..10].iter().all(|l| l.starts_with(&hostile)),
        "{lines:#?}"
    );
    assert!(
        lines[10].starts_with(
            "refused snmp.walk over the local socket: \
             127.0.0.1 lies outside the networks the node may send a credential to (991 refusals \
             left out"
        ),
        "{}",
        lines[10]
    );
    assert_eq!(asked.targets.load(Ordering::Relaxed), 0, "no request");
}

/// The most bytes the JSON of an answer of a walk takes where it holds more than one binding, as
/// the change stream's answer.
const ANSWER_BYTES_AT_MOST: usize = 16 * 1024 * 1024;

/// The bytes of the JSON of `value`, as the node writes it.
fn json_bytes(value: &Value) -> usize {
    serde_json::to_vec(value).unwrap().len()
}

/// The answers of a walk of the subtree below `root` with `limit`, asking again with `nextOid`
/// set to the last OID of each answer until one holds no binding, which is left out.
fn walk_pages(socket: &std::path::Path, root: &str, limit: usize) -> Vec<Value> {
    let mut pages = Vec::new();
    let mut next: Option<String> = None;
    loop {
        let mut params = serde_json::json!({
            "credentialUuid": CREDENTIAL.to_string(),
            "address": DEVICE_ADDRESS,
            "oid": root,
            "limit": limit,
        });
        if let Some(next) = &next {
            params["nextOid"] = Value::String(next.clone());
        }
        let page = imedge_adapter_compat::client::call(socket, "snmp.walk", params, None)
            .unwrap()
            .unwrap();
        let bindings = page["result"]["varBinds"].as_array().unwrap();
        let Some(last) = bindings.last() else {
            return pages;
        };
        next = Some(last[0].as_str().unwrap().to_owned());
        assert!(pages.len() < 100, "the walk ends");
        pages.push(page);
    }
}

/// Holds each answer of `pages` to the byte bound: within it, or a single binding; at least one
/// binding; and, where another answer follows, ending before the binding that would take it past.
/// Returns the OIDs of the bindings of all of them, in order.
fn bounded_oids(pages: &[Value]) -> Vec<String> {
    let mut oids = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let bindings = page["result"]["varBinds"].as_array().unwrap();
        let bytes = json_bytes(page);
        assert!(!bindings.is_empty(), "page {index} holds a binding");
        assert!(
            bytes <= ANSWER_BYTES_AT_MOST || bindings.len() == 1,
            "page {index} takes {bytes} bytes with {} bindings",
            bindings.len()
        );
        if let Some(following) = pages.get(index + 1) {
            let first = &following["result"]["varBinds"][0];
            assert!(
                bytes + 1 + json_bytes(first) > ANSWER_BYTES_AT_MOST,
                "page {index} of {bytes} bytes ends before a binding that fits"
            );
        }
        oids.extend(bindings.iter().map(|b| b[0].as_str().unwrap().to_owned()));
    }
    oids
}

// Ticket 16 of revision-2026-11-28, criterion 3: a page of `limit` 10,000 of a subtree of binary
// OCTET STRINGs, about 1.1 kB of zero-heavy binary each as large PortList bitmaps, would take
// more than 16 MiB of JSON; each page takes at most the bound, ends before the binding that would
// pass it, and a client that asks on from the last OID of each page gets every binding once.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn a_page_of_a_walk_ends_by_its_size_and_the_next_page_goes_on_from_its_last_oid() {
    let root = "1.3.6.1.2.1.17.7.1.4.3.1.2";
    let mut value = vec![0_u8; 1_100];
    value[0] = 0x80;
    let subtree: Vec<(Vec<u32>, SnmpValue)> = (1..=3_000)
        .map(|vlan| {
            let oid = arcs(&format!("{root}.{vlan}"));
            (oid, SnmpValue::OctetString(value.clone()))
        })
        .collect();
    let expected: Vec<String> = (1..=3_000).map(|vlan| format!("{root}.{vlan}")).collect();
    let device = Device::with(subtree);
    let rpc = rpc_allowing(
        Arc::default(),
        AllowedNetworks::Every,
        &Asked::default(),
        device,
    );
    serving(rpc, "walk-bytes", |socket| {
        let pages = walk_pages(socket, root, 10_000);
        assert!(pages.len() > 1, "the subtree takes more than one page");
        assert_eq!(bounded_oids(&pages), expected);
    });
}

// Ticket 16 of revision-2026-11-28, criterion 4 for a binding: a binding whose JSON alone takes
// more than the bound goes out alone as the first of a page, and the walk goes on after it.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn a_binding_larger_than_the_bound_goes_out_alone() {
    let root = "1.3.6.1.4.1.8072.9999.1";
    let huge = SnmpValue::OctetString(vec![1_u8; ANSWER_BYTES_AT_MOST / 6 + 1]);
    let small = SnmpValue::OctetString(b"port".to_vec());
    let device = Device::with([
        (arcs(&format!("{root}.1")), huge),
        (arcs(&format!("{root}.2")), small.clone()),
        (arcs(&format!("{root}.3")), small),
    ]);
    let rpc = rpc_allowing(
        Arc::default(),
        AllowedNetworks::Every,
        &Asked::default(),
        device,
    );
    serving(rpc, "walk-huge", |socket| {
        let pages = walk_pages(socket, root, 10_000);
        let held: Vec<usize> = pages
            .iter()
            .map(|p| p["result"]["varBinds"].as_array().unwrap().len())
            .collect();
        assert_eq!(held, [1, 2]);
        assert!(json_bytes(&pages[0]) > ANSWER_BYTES_AT_MOST);
        assert_eq!(
            bounded_oids(&pages),
            [1, 2, 3].map(|i| format!("{root}.{i}"))
        );
    });
}

/// Serves, as `name`, the answers of a finished discovery job of 6,144 responders,
/// 10.0.0-23.0-255, each with a sysName and a sysDescr of 300 control bytes, of which the label
/// keeps 255 each: about 3.2 kB of JSON a candidate, 19,466,081 bytes in all (measured). Returns
/// the lines the node logged meanwhile.
fn heavy_job(name: &str, test: impl FnOnce(&PathBuf, &Value)) -> Vec<String> {
    let asked = Asked {
        targets: Arc::default(),
        sweeps: Arc::new(Responders(AtomicUsize::new(0), Some(vec![1_u8; 300]))),
    };
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = Arc::clone(&lines);
    let rpc = rpc_allowing(
        Arc::default(),
        AllowedNetworks::Every,
        &asked,
        Device::new(),
    )
    .logging_to(move |line| log.lock().unwrap().push(line.to_owned()));
    serving(rpc, name, |socket| {
        let id = imedge_adapter_compat::client::call(
            socket,
            "snmp.scanRanges",
            serde_json::json!([
                CREDENTIAL.to_string(),
                imedge_domain::discovery::NEDI_SEED_GENERATOR,
                {"seed": "10.0.0-23.0-255"}
            ]),
            None,
        )
        .unwrap()
        .unwrap();
        test(socket, &id);
    });
    lines.lock().unwrap().clone()
}

/// The addresses of the heavy job's responders, in the order of its seed.
fn heavy_peers() -> Vec<String> {
    (0..24)
        .flat_map(|c| (0..=255).map(move |d| format!("10.0.{c}.{d}:161")))
        .collect()
}

/// A candidate of the heavy job as `snmp.getDiscoveryJobResults` writes it.
fn heavy_candidate(peer: &str) -> Value {
    let text = "\u{1}".repeat(255);
    serde_json::json!({
        "label": format!("{text}: {text}"),
        "peer": peer,
        "credential": CREDENTIAL.to_string(),
    })
}

// Ticket 16 of revision-2026-11-28, criterion 1 over the socket: the results of a finished job
// that take more than 16 MiB of JSON end before the candidate, by address, that would pass the
// bound, with one at least, each time they are asked, and the node's log holds one line that says
// so for the job, however often it is asked.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn the_results_of_a_discovery_job_end_by_their_size() {
    let mut by_address = heavy_peers();
    by_address.sort();
    let whole: usize = by_address
        .iter()
        .map(|p| json_bytes(&Value::String(p.clone())) + 1 + json_bytes(&heavy_candidate(p)) + 1)
        .sum();
    assert!(whole > ANSWER_BYTES_AT_MOST, "the job takes {whole} bytes");
    let mut cut = (Value::Null, 0);
    let logged = heavy_job("discovery-results", |socket, id| {
        for _ in 0..3 {
            let results = imedge_adapter_compat::client::call(
                socket,
                "snmp.getDiscoveryJobResults",
                serde_json::json!([id]),
                None,
            )
            .unwrap()
            .unwrap();
            let bytes = json_bytes(&results);
            let held = results.as_object().unwrap();
            assert!(bytes <= ANSWER_BYTES_AT_MOST, "{bytes} bytes");
            assert!(!held.is_empty());
            let peers: Vec<&String> = held.keys().collect();
            assert_eq!(
                peers,
                by_address.iter().take(held.len()).collect::<Vec<_>>()
            );
            for (peer, candidate) in held {
                assert_eq!(*candidate, heavy_candidate(peer));
            }
            let next = &by_address[held.len()];
            let more =
                json_bytes(&Value::String(next.clone())) + 1 + json_bytes(&heavy_candidate(next));
            assert!(
                bytes + 1 + more > ANSWER_BYTES_AT_MOST,
                "ends before a candidate that fits"
            );
            cut = (id.clone(), held.len());
        }
    });
    let (id, held) = cut;
    assert_eq!(
        logged,
        [format!(
            "the answer of snmp.getDiscoveryJobResults for the discovery job {id} is cut at the \
             bound of an answer: it holds the first {held} of 6144 candidates, by address"
        )]
    );
}

// Ticket 16 of revision-2026-11-28, criterion 2 as the maintainer decided it on 2026-11-29: read
// from `0-0` and on from each answer's `offset` until `results` is empty, each answer of the
// stream of the heavy job takes at most the bound. The stream keeps the last 1,000 candidates, as
// the PHP node's `MAXLEN ~ 1000`, which keeps an answer under the bound.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn each_answer_of_the_stream_of_a_discovery_job_takes_at_most_the_bound() {
    heavy_job("discovery-stream", |socket, id| {
        let mut offset = "0-0".to_owned();
        let mut streamed = Vec::new();
        loop {
            let answer = imedge_adapter_compat::client::call(
                socket,
                "snmp.streamDiscoveryJobResults",
                serde_json::json!([id, 0, offset]),
                None,
            )
            .unwrap()
            .unwrap();
            let bytes = json_bytes(&answer);
            assert!(bytes <= ANSWER_BYTES_AT_MOST, "{bytes} bytes");
            let results = answer["results"].as_array().unwrap();
            if results.is_empty() {
                break;
            }
            assert!(streamed.len() < 6_144, "the stream ends");
            streamed.extend(
                results
                    .iter()
                    .map(|r| r["peer"].as_str().unwrap().to_owned()),
            );
            offset = answer["offset"].as_str().unwrap().to_owned();
        }
        let peers = heavy_peers();
        assert_eq!(streamed, peers[peers.len() - 1_000..]);
    });
}

/// The interface table of a switch of `rows` interfaces whose ifName, ifAlias, and ifDescr hold
/// `bytes` control bytes each, which JSON writes in 6 bytes each: the columns of the scenario
/// interfaceConfig that take the most.
fn interfaces(rows: u32, bytes: usize) -> Vec<(Vec<u32>, SnmpValue)> {
    let value = SnmpValue::OctetString(vec![1_u8; bytes]);
    INTERFACE_TEXTS
        .iter()
        .flat_map(|column| {
            let value = value.clone();
            (1..=rows).map(move |row| (arcs(&format!("{column}.{row}")), value.clone()))
        })
        .collect()
}

/// The columns ifName, ifAlias, and ifDescr of IF-MIB.
const INTERFACE_TEXTS: [&str; 3] = [
    "1.3.6.1.2.1.31.1.1.1.1",
    "1.3.6.1.2.1.31.1.1.1.18",
    "1.3.6.1.2.1.2.2.1.2",
];

/// The message of the refusal of an answer of the scenario interfaceConfig past the bound.
const PAST_THE_BOUND: &str = "The answer of the scenario interfaceConfig would take more than \
    16777216 bytes, the bound of an answer, so the node sends none of its rows; snmp.walk reads \
    a table a page at a time";

/// The parameters of a call of the scenario interfaceConfig on the fixture's device.
fn interface_config() -> Value {
    serde_json::json!([CREDENTIAL.to_string(), DEVICE_ADDRESS, "interfaceConfig"])
}

// Ticket 06 of takeover-hardening, criteria 1 and 2: a switch of 10,000 interfaces whose ifName,
// ifAlias, and ifDescr hold 255 control bytes each takes an answer of snmp.scenario to about
// 46 MB of JSON. The node answers each call with an error that names the bound and the scenario,
// holds no rows, and tells the log once per call; the socket answers the next call, and the
// error, a few hundred bytes, crosses a peer link far within its frame bound.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn a_scenario_answer_past_the_bound_is_an_error_without_rows() {
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = Arc::clone(&lines);
    let rpc = rpc_allowing(
        Arc::default(),
        AllowedNetworks::Every,
        &Asked::default(),
        Device::with(interfaces(10_000, 255)),
    )
    .logging_to(move |line| log.lock().unwrap().push(line.to_owned()));
    serving(rpc, "scenario-bound", |socket| {
        for _ in 0..2 {
            let error = imedge_adapter_compat::client::call(
                socket,
                "snmp.scenario",
                interface_config(),
                None,
            )
            .unwrap()
            .unwrap_err();
            assert_eq!(
                (error.code, error.message.as_str()),
                (imedge_wire::jsonrpc::METHOD_FAILED, PAST_THE_BOUND)
            );
        }
        let system = serde_json::json!([CREDENTIAL.to_string(), DEVICE_ADDRESS, "sysInfo"]);
        let answer = imedge_adapter_compat::client::call(socket, "snmp.scenario", system, None)
            .unwrap()
            .unwrap();
        assert_eq!(answer["result"]["varBinds"].as_array().unwrap().len(), 11);
    });
    let told = "refused the answer of snmp.scenario interfaceConfig at 127.0.0.1:26101: its 30000 \
                bindings would take more than 16777216 bytes, the bound of an answer";
    assert_eq!(*lines.lock().unwrap(), [told, told]);
}

// Ticket 06 of takeover-hardening, criterion 4: a table scenario whose answer fits the bound holds
// every row of every column, 10,000 interfaces of 40 control bytes in each text, about 8.6 MB.
// Verifies: API-icinga-via-compat-adapter
#[test]
fn a_scenario_answer_within_the_bound_holds_every_row() {
    let rpc = rpc_allowing(
        Arc::default(),
        AllowedNetworks::Every,
        &Asked::default(),
        Device::with(interfaces(10_000, 40)),
    );
    serving(rpc, "scenario-within", |socket| {
        let answer =
            imedge_adapter_compat::client::call(socket, "snmp.scenario", interface_config(), None)
                .unwrap()
                .unwrap();
        let mut oids: Vec<String> = answer["result"]["varBinds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b[0].as_str().unwrap().to_owned())
            .collect();
        oids.sort();
        let mut expected: Vec<String> = INTERFACE_TEXTS
            .iter()
            .flat_map(|column| (1..=10_000).map(move |row| format!("{column}.{row}")))
            .collect();
        expected.sort();
        assert_eq!(oids, expected);
        assert!(json_bytes(&answer) <= ANSWER_BYTES_AT_MOST);
    });
}
