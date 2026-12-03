//! The receivers against Icinga 2 itself (criterion 9 of ticket 10 of the hub): Icinga 2 runs as
//! a process of the test's user with a configuration of the test, checks a host and a service
//! every second, rotates its perfdata into a spool, and serves its API over TLS with a certificate
//! of a CA of the test. The spool receiver and the receiver of the event stream each write into a
//! metric store of their own, and each store then holds the files of both checks.
//!
//! The ticket asks for Icinga 2 in a rootless Podman container the tests start; the Dev Container
//! has no container engine, so the test runs the program `icinga2` instead (the maintainer's
//! decision 22 of 2026-12-01). The test is ignored everywhere, CI included: it runs only when
//! asked for with `--ignored`, and then fails where `icinga2` is not installed.

mod common;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::{Records, available, directory, open, program};
use imedge_adapter_icinga::api::{ApiSettings, IcingaApi, StreamReceiver};
use imedge_adapter_icinga::spool::Spool;
use imedge_adapter_pki::testing::{Holder, TestCa};
use imedge_app::performance::{PerformanceIngest, subject};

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
/// `dir/spool` every two seconds, and the API on `port` with the user `imedge`.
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
  permissions = [ "events/checkresult" ]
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
