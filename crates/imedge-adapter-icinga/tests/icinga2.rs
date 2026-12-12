//! The receivers against Icinga 2 itself (criterion 9 of ticket 10 of the hub): Icinga 2 runs as
//! a process of the test's user with a configuration of the test, checks a host and a service
//! every second, rotates its perfdata into a spool, and serves its API over TLS with a certificate
//! of a CA of the test. The spool receiver and the receiver of the event stream each write into a
//! metric store of their own, and each store then holds the files of both checks. The events of
//! traps (criterion 8 of ticket 13 of the hub) go to the same Icinga 2, whose configuration
//! defines the passive service `SNMP Traps` by an apply rule.
//!
//! The tickets ask for Icinga 2 in a rootless Podman container the tests start; the Dev Container
//! has no container engine, so the tests run the program `icinga2` instead (the maintainer's
//! decision 22 of 2026-12-01). The tests are ignored everywhere, CI included: they run only when
//! asked for with `--ignored`, and then fail where `icinga2` is not installed.

mod common;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::{Records, available, directory, open, program};
use imedge_adapter_icinga::api::{ApiSettings, IcingaApi, StreamReceiver};
use imedge_adapter_icinga::spool::Spool;
use imedge_adapter_icinga::traps::IcingaTraps;
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_app::performance::{PerformanceIngest, subject};
use imedge_app::ports::{TrapDelivery, TrapEvents};
use imedge_domain::{KeptTrap, StreamPosition, Trap, TrapBinding, TrapKind, TrapVersion};
use uuid::Uuid;

/// Icinga 2, stopped when dropped.
struct Icinga2(Child);

impl Drop for Icinga2 {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn user() -> (String, String) {
    let id = |flag: &str| {
        let output = Command::new("id").arg(flag).output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    (id("-un"), id("-gn"))
}

/// The configuration of Icinga 2 in `dir`: a host `web01` and its service `ping`, both checked
/// every second by the command `dummy` with performance data, the perfdata writer rotating into
/// `dir/spool` every two seconds, the API on `port` with the user `imedge`, and the hosts of the
/// targets `TARGET`, with the passive service `SNMP Traps` by an apply rule, and `UNSERVED`,
/// without it.
fn configuration(dir: &Path, port: u16) -> String {
    format!(
        r#"
const NodeName = "localhost"
const ZoneName = "localhost"
include <itl>
object Endpoint NodeName {{}}
object Zone ZoneName {{ endpoints = [ NodeName ] }}
object CheckerComponent "checker" {{}}
object PerfdataWriter "perfdata" {{
  host_perfdata_path = "{dir}/perfdata/host-perfdata"
  service_perfdata_path = "{dir}/perfdata/service-perfdata"
  host_temp_path = "{dir}/perfdata/host-perfdata"
  service_temp_path = "{dir}/perfdata/service-perfdata"
  host_format_template = "DATATYPE::HOSTPERFDATA\tTIMET::$host.last_check$\tHOSTNAME::$host.name$\tHOSTPERFDATA::$host.perfdata$\tHOSTCHECKCOMMAND::$host.check_command$\tHOSTSTATE::$host.state$\tHOSTSTATETYPE::$host.state_type$"
  service_format_template = "DATATYPE::SERVICEPERFDATA\tTIMET::$service.last_check$\tHOSTNAME::$host.name$\tSERVICEDESC::$service.name$\tSERVICEPERFDATA::$service.perfdata$\tSERVICECHECKCOMMAND::$service.check_command$\tHOSTSTATE::$host.state$\tHOSTSTATETYPE::$host.state_type$\tSERVICESTATE::$service.state$\tSERVICESTATETYPE::$service.state_type$"
  rotation_interval = 2s
}}
object ApiListener "api" {{
  bind_host = "127.0.0.1"
  bind_port = {port}
  cert_path = "{dir}/certs/api.pem"
  key_path = "{dir}/certs/api.key"
  ca_path = "{dir}/certs/ca.pem"
  accept_config = false
  accept_commands = false
}}
object ApiUser "imedge" {{
  password = "secret of the test"
  permissions = [ "events/checkresult", "actions/process-check-result", "objects/query/Service" ]
}}
object Host "web01" {{
  check_command = "dummy"
  check_interval = 1s
  retry_interval = 1s
  vars.dummy_text = "OK | rta=0.25ms;3000;5000;0 pl=0%;80;100;0"
}}
object Service "ping" {{
  host_name = "web01"
  check_command = "dummy"
  check_interval = 1s
  retry_interval = 1s
  vars.dummy_text = "OK | load1=0.5;5;10;0 used=42c"
}}
object Host "{TARGET}" {{
  check_command = "dummy"
  enable_active_checks = false
  vars.traps = true
}}
object Host "{UNSERVED}" {{
  check_command = "dummy"
  enable_active_checks = false
}}
apply Service "SNMP Traps" {{
  check_command = "dummy"
  enable_active_checks = false
  enable_passive_checks = true
  max_check_attempts = 1
  volatile = true
  vars.dummy_state = 0
  vars.dummy_text = "No trap since the last check"
  assign where host.vars.traps
}}
"#,
        dir = dir.display()
    )
}

/// Starts Icinga 2 in `dir` as the test's user, with its paths in `dir`.
fn start(icinga2: &Path, dir: &Path, port: u16) -> Icinga2 {
    for sub in [
        "perfdata", "spool", "certs", "lib", "log", "cache", "run", "var",
    ] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let config = dir.join("icinga2.conf");
    std::fs::write(&config, configuration(dir, port)).unwrap();
    let (user, group) = user();
    let define = |name: &str, value: &str| format!("{name}={value}");
    let at = |sub: &str| dir.join(sub).display().to_string();
    let mut command = Command::new(icinga2);
    command.arg("daemon").arg("-c").arg(&config);
    for (name, value) in [
        ("RunAsUser", user.clone()),
        ("RunAsGroup", group.clone()),
        ("ConfigDir", dir.display().to_string()),
        ("DataDir", at("lib")),
        ("LogDir", at("log")),
        ("CacheDir", at("cache")),
        ("SpoolDir", at("spool")),
        ("RunDir", at("run")),
        ("InitRunDir", at("run")),
        ("LocalStateDir", at("var")),
        ("StatePath", format!("{}/icinga2.state", at("lib"))),
        ("ObjectsPath", format!("{}/icinga2.debug", at("cache"))),
        ("PidPath", format!("{}/icinga2.pid", at("run"))),
        ("VarsPath", format!("{}/icinga2.vars", at("cache"))),
    ] {
        command.arg("-D").arg(define(name, &value));
    }
    Icinga2(
        command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

/// The host of a target whose traps Icinga 2 shows, and one whose host lacks the service.
const TARGET: Uuid = Uuid::from_u128(0x7a7a_7a7a_7a7a_4a7a_8a7a_7a7a_7a7a_7a7a);
const UNSERVED: Uuid = Uuid::from_u128(0x7b7b_7b7b_7b7b_4b7b_8b7b_7b7b_7b7b_7b7b);
const NODE: Uuid = Uuid::from_u128(0xe1e1_e1e1_e1e1_4e1e_8e1e_e1e1_e1e1_e1e1);

/// A trap of `target` at the position `ms`.
fn trap(target: Uuid, ms: u64) -> KeptTrap {
    KeptTrap {
        position: StreamPosition { ms, seq: 1 },
        target,
        trap: Trap {
            received_ms: ms,
            source: "192.0.2.11".parse().unwrap(),
            version: TrapVersion::V2c,
            kind: TrapKind::Trap,
            trap_oid: "1.3.6.1.6.3.1.1.5.3".into(),
            uptime: 4200,
            bindings: vec![TrapBinding {
                oid: "1.3.6.1.2.1.2.2.1.1.3".into(),
                kind: "integer".into(),
                value: "3".into(),
            }],
            cut: false,
        },
    }
}

/// The state, the output, and the check source of the service `SNMP Traps` of `TARGET`, as the
/// API of Icinga 2 on `port` shows them.
fn traps_service(ca: &TestCa, port: u16) -> serde_json::Value {
    let roots: Vec<_> =
        rustls::pki_types::pem::PemObject::pem_slice_iter(ca.certificate().as_bytes())
            .map(Result::unwrap)
            .collect::<Vec<rustls::pki_types::CertificateDer<'static>>>();
    let mut store = rustls::RootCertStore::empty();
    for root in roots {
        store.add(root).unwrap();
    }
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(store)
    .with_no_client_auth();
    let client = reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .build()
        .unwrap();
    let url = format!(
        "https://localhost:{port}/v1/objects/services/{TARGET}!SNMP%20Traps?attrs=state&\
         attrs=last_check_result"
    );
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let answer = client
                .get(url)
                .basic_auth("imedge", Some("secret of the test"))
                .header("Accept", "application/json")
                .send()
                .await
                .unwrap();
            let body = answer.bytes().await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            body["results"][0]["attrs"].clone()
        })
}

/// A port of the loopback that was free a moment ago.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Whether the inventory of the store in `dir` holds a file of the subject `device` and the
/// metric `metric`.
fn holds(dir: &Path, device: &str, metric: &str) -> bool {
    std::fs::read_to_string(dir.join("imedge-rrd-inventory.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .any(|e| e["device"] == device && e["metric"] == metric)
}

// Criterion 9 of ticket 10 of the hub: Icinga 2 runs checks, and the spool receiver and the
// receiver of the event stream write their performance data into a metric store each.
// Verifies: ARC-roles-by-composition, OPS-crates-chosen-per-port
#[test]
#[ignore = "needs the program icinga2 on the PATH; run with --ignored"]
fn the_receivers_write_what_icinga_2_checks() {
    let Some(icinga2) = program("icinga2") else {
        panic!("icinga2 is not installed: install it, or run this test where it is");
    };
    if !available() {
        return;
    }
    let dir = directory("icinga2");
    let ca = TestCa::new("Icinga CA of the test");
    let issued = ca.issue(&Holder {
        common_name: "localhost".into(),
        node: None,
        dns: Some("localhost".into()),
        roles: None,
    });
    let icinga = dir.join("icinga");
    std::fs::create_dir_all(icinga.join("certs")).unwrap();
    std::fs::write(icinga.join("certs/api.pem"), &issued.certificate).unwrap();
    std::fs::write(icinga.join("certs/api.key"), &issued.key).unwrap();
    std::fs::write(icinga.join("certs/ca.pem"), ca.certificate()).unwrap();
    let port = free_port();
    let _running = start(&icinga2, &icinga, port);

    let (spool_stores, spool_store) = open(&dir.join("spool-store"));
    let (stream_stores, stream_store) = open(&dir.join("stream-store"));
    let spool = Spool::new(
        icinga.join("perfdata"),
        Arc::new(PerformanceIngest::new(spool_store, Arc::new(Records::default()), 100).unwrap()),
    );
    let stream = StreamReceiver::new(
        IcingaApi::new(&ApiSettings {
            url: format!("https://localhost:{port}"),
            user: "imedge".into(),
            password: "secret of the test".into(),
            ca: ca.certificate().as_bytes().to_vec(),
        })
        .unwrap(),
        "imedge-hub-test".into(),
        Arc::new(PerformanceIngest::new(stream_store, Arc::new(Records::default()), 100).unwrap()),
    );
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let following = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(stream.run(&stopping));
    });
    let host = subject("web01").to_string();
    let deadline = Instant::now() + Duration::from_secs(60);
    let wrote =
        |store: &str| holds(&dir.join(store), &host, "") && holds(&dir.join(store), &host, "ping");
    while !(wrote("spool-store") && wrote("stream-store")) {
        assert!(
            Instant::now() < deadline,
            "the receivers wrote no file of each check within a minute"
        );
        spool.read().unwrap();
        std::thread::sleep(Duration::from_millis(500));
    }
    stop.store(true, Ordering::Relaxed);
    following.join().unwrap();
    spool_stores.stop();
    stream_stores.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}

// Criterion 8 of ticket 13 of the hub, decision 37 of the maintainer: the event of a trap becomes
// the result of the passive service `SNMP Traps` of the target's host in Icinga 2, a WARNING whose
// output ends with the node UUID and the trap's position and whose check source is the node; a
// host without that service refuses the event for good.
// Verifies: G-10, API-hub-link-drops-deleted-nodes, OPS-crates-chosen-per-port
#[test]
#[ignore = "needs the program icinga2 on the PATH; run with --ignored"]
fn icinga_2_records_the_event_of_a_trap_on_the_service_of_its_host() {
    let Some(icinga2) = program("icinga2") else {
        panic!("icinga2 is not installed: install it, or run this test where it is");
    };
    let dir = directory("icinga2-traps");
    let ca = TestCa::new("Icinga CA of the test");
    let issued = ca.issue(&Holder {
        common_name: "localhost".into(),
        node: None,
        dns: Some("localhost".into()),
        roles: None,
    });
    let icinga = dir.join("icinga");
    std::fs::create_dir_all(icinga.join("certs")).unwrap();
    std::fs::write(icinga.join("certs/api.pem"), &issued.certificate).unwrap();
    std::fs::write(icinga.join("certs/api.key"), &issued.key).unwrap();
    std::fs::write(icinga.join("certs/ca.pem"), ca.certificate()).unwrap();
    let port = free_port();
    let _running = start(&icinga2, &icinga, port);
    let traps = IcingaTraps::new(&ApiSettings {
        url: format!("https://localhost:{port}"),
        user: "imedge".into(),
        password: "secret of the test".into(),
        ca: ca.certificate().as_bytes().to_vec(),
    })
    .unwrap();

    let sent = trap(TARGET, 1_796_000_000_123);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match traps.send(NODE, &sent) {
            TrapDelivery::Taken => break,
            other => {
                assert!(
                    Instant::now() < deadline,
                    "Icinga 2 took no trap: {other:?}"
                );
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
    let attrs = traps_service(&ca, port);
    assert_eq!(attrs["state"], 1.0, "WARNING: {attrs}");
    let result = &attrs["last_check_result"];
    let output = result["output"].as_str().unwrap();
    assert!(
        output.ends_with(&format!("Trap {NODE}/1796000000123-1")),
        "{output}"
    );
    assert!(output.contains("1.3.6.1.6.3.1.1.5.3"), "{output}");
    assert_eq!(result["check_source"], NODE.to_string());
    assert!(
        matches!(
            traps.send(NODE, &trap(UNSERVED, 1_796_000_000_124)),
            TrapDelivery::Refused(_)
        ),
        "a host without the service refuses the trap for good"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
