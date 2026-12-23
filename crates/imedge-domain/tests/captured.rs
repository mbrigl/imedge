//! Walks of real devices, captured and anonymised by `tools/walks/walks.py`, replayed through the
//! profile each is classified to: the walk under `tests/captured/` yields, scenario by scenario,
//! the inventory records and measurements its golden file `<walk>.records` holds
//! (ARC-scenarios-neutral-in-domain). The golden files are the Rust node's own: they hold what the
//! node read from the walk when it was taken, so that a change to a scenario or a profile that
//! changes what a real device yields shows in review. `IMEDGE_WRITE_GOLDEN=1` writes them anew
//! instead of comparing.
//!
//! `devcontainer-snmpd` is the agent of net-snmp 5.9.4 in the Dev Container, with the bgpd of FRR
//! 10.3 attached over AgentX and in session with a second one (`tools/walks/lab.sh`), captured on
//! 2026-11-25: a device of the family `linux-net-snmp`.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::Path;
use std::time::SystemTime;

use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{
    DeviceIdentity, EventState, InventoryRecord, Profiles, RawValue, Request, Scenario, SnmpRequest,
};

const CAPTURED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/captured");

fn identity_of(walk: &RecordedWalk) -> DeviceIdentity {
    let raw = walk.answer(&SnmpRequest::Get(vec![
        vec![1, 3, 6, 1, 2, 1, 1, 2, 0],
        vec![1, 3, 6, 1, 2, 1, 1, 1, 0],
    ]));
    let mut identity = DeviceIdentity::default();
    for (name, value) in raw {
        match (name.as_str(), value) {
            ("1.3.6.1.2.1.1.2.0", RawValue::ObjectIdentifier(oid)) => {
                identity.sys_object_id = Some(oid);
            }
            ("1.3.6.1.2.1.1.1.0", RawValue::Octets(text)) => {
                identity.sys_descr = Some(String::from_utf8_lossy(&text).into_owned());
            }
            _ => {}
        }
    }
    identity
}

fn line(record: &InventoryRecord) -> String {
    let parts: Vec<String> = record
        .key
        .iter()
        .chain(&record.fields)
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    format!("{} {}", record.kind, parts.join(" "))
}

/// What the node reads from the walk as the golden file writes it: the profile, the scenarios it
/// selects by the probes the walk answers, and the records and measurements of each.
fn replay(walk: &RecordedWalk) -> String {
    let profile = Profiles::embedded().classify(&identity_of(walk));
    let answered: Vec<Vec<u32>> = profile
        .probes()
        .into_iter()
        .filter(|probe| {
            !walk
                .answer(&SnmpRequest::Table(vec![probe.clone()]))
                .is_empty()
        })
        .collect();
    let scenarios = profile.select(&answered);
    let mut out = format!(
        "# profile {}\n# scenarios {}\n",
        profile.name,
        scenarios.join(" ")
    );
    let target = "192.0.2.1:161".parse().unwrap();
    for name in &scenarios {
        let scenario = Scenario::defined(name).unwrap();
        let Request::Snmp(request) = &scenario.source.request else {
            continue;
        };
        let raw = walk.answer(request);
        out.push_str(&format!("\n## {name}\n"));
        for record in scenario.records(&raw) {
            out.push_str(&line(&record));
            out.push('\n');
        }
        let (measurements, _) =
            scenario.record(target, &raw, SystemTime::now(), &mut EventState::default());
        for m in measurements {
            out.push_str(&format!(
                "{}[{}] {} {:?} {}\n",
                m.metric,
                m.instance.as_deref().unwrap_or(""),
                m.field,
                m.kind,
                m.value
            ));
        }
    }
    out
}

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn each_captured_walk_yields_the_records_of_its_golden_file() {
    let write = std::env::var("IMEDGE_WRITE_GOLDEN").as_deref() == Ok("1");
    let mut walks = 0;
    for entry in std::fs::read_dir(CAPTURED).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        // A walk of the default context; one of another context, NAME@CONTEXT, is not
        // classified on its own.
        let Some(stem) = name.strip_suffix(".snmprec") else {
            continue;
        };
        if stem.contains('@') {
            continue;
        }
        walks += 1;
        let walk = RecordedWalk::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let got = replay(&walk);
        let golden = Path::new(CAPTURED).join(format!("{stem}.records"));
        if write {
            std::fs::write(&golden, &got).unwrap();
            continue;
        }
        let want = std::fs::read_to_string(&golden).unwrap_or_else(|e| {
            panic!("{}: {e}; IMEDGE_WRITE_GOLDEN=1 writes it", golden.display())
        });
        assert!(
            got == want,
            "{stem}: the replay differs from {}",
            golden.display()
        );
    }
    assert!(walks > 0, "no captured walk in {CAPTURED}");
}

/// The capture of the Dev Container's snmpd is a device of `linux-net-snmp`: it is classified so,
/// the host resources and UCD-SNMP-MIB of its default configuration yield, laTable with the rows
/// 1, 2, and 3, and it answers FRR's BGP4V2-MIB with its one peer, established. ENTITY-MIB and
/// ifStackTable yield nothing: net-snmp serves neither on Linux without further modules.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn the_snmpd_of_the_dev_container_is_a_device_of_linux_net_snmp() {
    let text =
        std::fs::read_to_string(Path::new(CAPTURED).join("devcontainer-snmpd.snmprec")).unwrap();
    let got = replay(&RecordedWalk::parse(&text).unwrap());
    assert!(got.starts_with("# profile linux-net-snmp\n"), "{got:.200}");
    let section = |name: &str| -> Vec<&str> {
        got.split(&format!("\n## {name}\n"))
            .nth(1)
            .map(|rest| rest.split("\n## ").next().unwrap().lines().collect())
            .unwrap_or_default()
    };
    for name in [
        "processor-load",
        "storage",
        "filesystems",
        "processes",
        "installed-software",
        "ucd-memory",
        "ucd-cpu",
        "interface-traffic",
    ] {
        assert!(!section(name).is_empty(), "{name} yields nothing");
    }
    for name in ["physical-entities", "entity-sensors", "interface-stack"] {
        assert!(section(name).iter().all(|l| l.is_empty()), "{name}");
    }
    let load: Vec<&str> = section("ucd-load")
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(load.len(), 3, "{load:?}");
    for (line, row) in load.iter().zip(["[1]", "[2]", "[3]"]) {
        assert!(line.starts_with(&format!("ucd_load{row}")), "{line}");
    }
    let peers: Vec<&str> = got.lines().filter(|l| l.starts_with("bgp_peer ")).collect();
    assert_eq!(peers.len(), 1, "{peers:?}");
    assert!(peers[0].contains("state=established"), "{}", peers[0]);
}
