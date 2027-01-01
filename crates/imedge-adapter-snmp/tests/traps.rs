//! The receiver of traps against a sender of its own (G-10): `snmptrap` of net-snmp sends SNMPv1,
//! SNMPv2c, and SNMPv3 traps and informs over UDP from the addresses of targets and of no target,
//! with the targets' credentials and with wrong ones. The receiver hands what it takes to the
//! intake of the application, whose queue a writer takes to a store in memory.
//!
//! The tests need `snmptrap` on the `PATH`, which the Dev Container and CI install with the
//! package `snmp`. Without it they check nothing and say so, but in CI (`CI` set) they fail.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use common::scratch;
use imedge_adapter_snmp::{TrapReceiver, TrapSettings};
use imedge_app::Identities;
use imedge_app::inventory::Health;
use imedge_app::ports::{StateStore, TrapStore};
use imedge_app::snmp::{AuthProtocol, PrivProtocol, Secret, Security, SnmpCredential};
use imedge_app::targets::{KnownTarget, KnownTargets, NamedCredential};
use imedge_app::traps::{TrapCounts, TrapIntake, keep_traps};
use imedge_domain::{
    Change, Fields, InventoryRecord, KeptTrap, RecordUpdate, StreamPosition, Target, Trap,
    TrapKind, TrapVersion,
};
use uuid::Uuid;

const SENDER: &str = "snmptrap";
const COMMUNITY: &str = "c0mmunity-Secret-of-traps";
const USER: &str = "trap-user";
const AUTH_PASSWORD: &str = "Auth-trap-pass-Secret";
const PRIV_PASSWORD: &str = "Priv-trap-pass-Secret";
const WRONG_PASSWORD: &str = "Wrong-trap-pass-Secret";

/// The target of SNMPv1 and SNMPv2c, at 127.0.0.1; the target of SNMPv3, at 127.0.0.2. Nothing is
/// at 127.0.0.3.
const COMMUNITY_TARGET: Uuid = Uuid::from_u128(0xc0);
const USER_TARGET: Uuid = Uuid::from_u128(0x3);

/// linkDown, as the traps name it.
const LINK_DOWN: &str = "1.3.6.1.6.3.1.1.5.3";

/// A state store the targets need for nothing but forgetting.
struct NoStore;

impl StateStore for NoStore {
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

/// The traps the writer took, in their order.
#[derive(Default)]
struct Memory(Mutex<Vec<(Uuid, Trap)>>);

impl TrapStore for Memory {
    fn keep_traps(&self, traps: &[(Uuid, Trap)], _: u32, _: u64) -> io::Result<u64> {
        self.0.lock().unwrap().extend_from_slice(traps);
        Ok(0)
    }
    fn recent_traps(&self, _: Uuid, _: usize) -> io::Result<Vec<KeptTrap>> {
        unimplemented!()
    }
    fn trim_traps(&self, _: u32, _: u64) -> io::Result<u64> {
        Ok(0)
    }
}

/// What the tests and the receiver log, the lines of `tracing` of async-snmp among them.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

fn user_credential() -> SnmpCredential {
    SnmpCredential::V3 {
        user: USER.into(),
        context: String::new(),
        security: Security::AuthPriv {
            auth: AuthProtocol::Sha256,
            auth_password: Secret::new(AUTH_PASSWORD),
            privacy: PrivProtocol::Aes128,
            priv_password: Secret::new(PRIV_PASSWORD),
        },
    }
}

/// The receiver on a free port of 127.0.0.1, its intake, and the writer to the store.
struct Rig {
    dir: PathBuf,
    address: SocketAddr,
    known: Arc<KnownTargets>,
    receiver: Option<TrapReceiver>,
    intake: Arc<TrapIntake>,
    store: Arc<Memory>,
    stopping: Arc<AtomicBool>,
    writer: Option<JoinHandle<()>>,
    log: Log,
}

/// Hands the node what [`handed`] holds for `user`.
fn hand_over(known: &KnownTargets, user: SnmpCredential) {
    let (credentials, targets) = handed(user);
    known
        .set_credentials_and_targets(credentials, targets)
        .unwrap();
}

/// The credentials and the targets the hub hands the node: the target of a community at 127.0.0.1
/// and the target of an SNMPv3 user at 127.0.0.2, with `user` as the credential of that user.
fn handed(user: SnmpCredential) -> (Vec<NamedCredential>, Vec<KnownTarget>) {
    let credentials = vec![
        NamedCredential {
            uuid: Uuid::from_u128(0x10),
            name: "community".into(),
            credential: Arc::new(SnmpCredential::V2c {
                community: Secret::new(COMMUNITY),
            }),
        },
        NamedCredential {
            uuid: Uuid::from_u128(0x20),
            name: "user".into(),
            credential: Arc::new(user),
        },
    ];
    let target = |uuid, address: &str, credential| KnownTarget {
        uuid,
        target: Target {
            address: address.parse().unwrap(),
            port: Some(161),
        },
        credential: Uuid::from_u128(credential),
        health: Health::Pending,
    };
    let targets = vec![
        target(COMMUNITY_TARGET, "127.0.0.1", 0x10),
        target(USER_TARGET, "127.0.0.2", 0x20),
    ];
    (credentials, targets)
}

impl Rig {
    /// The receiver started with the targets handed over before.
    fn start(name: &str) -> Option<Rig> {
        Rig::start_with(name, true, "127.0.0.1:0")
    }

    /// The receiver started on `listen` with the targets handed over before it where `handed`,
    /// else with none: as every node starts, since the hub hands them over once the node runs.
    /// The traps go to its port at 127.0.0.1.
    fn start_with(name: &str, handed: bool, listen: &str) -> Option<Rig> {
        if Command::new(SENDER)
            .arg("-V")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_err()
        {
            assert!(
                std::env::var_os("CI").is_none(),
                "{SENDER} must be installed in CI"
            );
            eprintln!("{SENDER} is not installed: this test checks nothing");
            return None;
        }
        let dir = scratch(&format!("traps-{name}"));
        let known = Arc::new(KnownTargets::new(
            Arc::new(NoStore),
            Identities::new(HashMap::new()),
        ));
        if handed {
            hand_over(&known, user_credential());
        }
        let (intake, queue) = TrapIntake::new(known.clone());
        let intake = Arc::new(intake);
        let log = Log::default();
        let report: Arc<dyn Fn(&str) + Send + Sync> = {
            let log = log.clone();
            Arc::new(move |line: &str| {
                let mut log = log.clone();
                let _ = io::Write::write_all(&mut log, format!("{line}\n").as_bytes());
            })
        };
        let settings = TrapSettings {
            listen: listen.parse().unwrap(),
            state_dir: dir.clone(),
        };
        let receiver = TrapReceiver::start(&settings, intake.clone(), report).unwrap();
        let address = SocketAddr::from(([127, 0, 0, 1], receiver.local_addr().port()));
        let store = Arc::new(Memory::default());
        let stopping = Arc::new(AtomicBool::new(false));
        let writer = {
            let (store, stopping) = (store.clone(), stopping.clone());
            std::thread::spawn(move || {
                keep_traps(&queue, &*store, 1_000, &|e| panic!("{e}"), &stopping);
            })
        };
        Some(Rig {
            dir,
            address,
            known,
            receiver: Some(receiver),
            intake,
            store,
            stopping,
            writer: Some(writer),
            log,
        })
    }

    /// Runs `snmptrap` from `from` with `args`, then the target address, then `rest`.
    fn send(&self, from: &str, args: &[&str], rest: &[&str]) -> Output {
        let persistent = self.dir.join("net-snmp");
        std::fs::create_dir_all(&persistent).unwrap();
        Command::new(SENDER)
            .env("SNMP_PERSISTENT_DIR", &persistent)
            .env("SNMPCONFPATH", &persistent)
            .env("MIBS", "")
            .env("MIBDIRS", self.dir.join("no-mibs"))
            .arg(format!("--clientaddr={from}"))
            .args(["-t", "1", "-r", "2"])
            .args(args)
            .arg(self.address.to_string())
            .args(rest)
            .output()
            .unwrap()
    }

    fn v2c(&self, from: &str, community: &str, extra: &[&str], payload: &str) -> Output {
        let mut args = vec!["-v", "2c", "-c", community];
        args.extend_from_slice(extra);
        self.send(
            from,
            &args,
            &["", LINK_DOWN, "1.3.6.1.2.1.2.2.1.2.7", "s", payload],
        )
    }

    fn v3(&self, from: &str, auth_password: &str, extra: &[&str], payload: &str) -> Output {
        let mut args = vec![
            "-v",
            "3",
            "-u",
            USER,
            "-l",
            "authPriv",
            "-a",
            "SHA-256",
            "-A",
            auth_password,
            "-x",
            "AES",
            "-X",
            PRIV_PASSWORD,
        ];
        args.extend_from_slice(extra);
        self.send(
            from,
            &args,
            &["", LINK_DOWN, "1.3.6.1.2.1.2.2.1.2.7", "s", payload],
        )
    }

    /// Waits until `done` holds of the counts, at most 30 seconds.
    fn counted(&self, done: impl Fn(&TrapCounts) -> bool) -> TrapCounts {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let counts = self.intake.counts();
            if done(&counts) {
                return counts;
            }
            assert!(Instant::now() < deadline, "the counts stay {counts:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn kept(&self) -> Vec<(Uuid, Trap)> {
        self.store.0.lock().unwrap().clone()
    }

    fn payloads(&self) -> Vec<(Uuid, TrapVersion, TrapKind, String)> {
        self.kept()
            .into_iter()
            .map(|(target, trap)| {
                let payload = trap
                    .bindings
                    .iter()
                    .find(|b| b.oid == "1.3.6.1.2.1.2.2.1.2.7")
                    .map(|b| b.value.clone())
                    .unwrap_or_default();
                (target, trap.version, trap.kind, payload)
            })
            .collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if let Some(receiver) = self.receiver.take() {
            receiver.stop();
        }
        self.stopping.store(true, Ordering::Release);
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The boots of the receiver's engine, as its file in `dir` records them.
fn engine_boots(dir: &std::path::Path) -> u32 {
    let text = std::fs::read_to_string(dir.join("snmp-trap-engine")).unwrap();
    text.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn succeeded(output: &Output) -> bool {
    output.status.success()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// Verifies: G-10
#[test]
fn traps_and_informs_of_every_version_are_kept_for_their_target_and_the_inform_is_acknowledged() {
    let Some(rig) = Rig::start("versions") else {
        return;
    };
    let v1 = rig.send(
        "127.0.0.1",
        &["-v", "1", "-c", COMMUNITY],
        &[
            "1.3.6.1.4.1.8072.2.3",
            "127.0.0.1",
            "2",
            "0",
            "",
            "1.3.6.1.2.1.2.2.1.2.7",
            "s",
            "v1 trap",
        ],
    );
    assert!(succeeded(&v1), "{}", stderr(&v1));
    rig.counted(|c| c.kept == 1);
    let v2c = rig.v2c("127.0.0.1", COMMUNITY, &[], "v2c trap");
    assert!(succeeded(&v2c), "{}", stderr(&v2c));
    rig.counted(|c| c.kept == 2);
    // snmptrap -Ci waits for the response and fails without one.
    let inform = rig.v2c("127.0.0.1", COMMUNITY, &["-Ci"], "v2c inform");
    assert!(
        succeeded(&inform),
        "the v2c inform was not acknowledged: {}",
        stderr(&inform)
    );
    rig.counted(|c| c.kept == 3);
    let v3 = rig.v3("127.0.0.2", AUTH_PASSWORD, &[], "v3 trap");
    assert!(succeeded(&v3), "{}", stderr(&v3));
    rig.counted(|c| c.kept == 4);
    let v3_inform = rig.v3("127.0.0.2", AUTH_PASSWORD, &["-Ci"], "v3 inform");
    assert!(
        succeeded(&v3_inform),
        "the v3 inform was not acknowledged: {}",
        stderr(&v3_inform)
    );
    let counts = rig.counted(|c| c.kept == 5);
    assert_eq!(
        rig.payloads(),
        [
            (
                COMMUNITY_TARGET,
                TrapVersion::V1,
                TrapKind::Trap,
                "v1 trap".to_owned()
            ),
            (
                COMMUNITY_TARGET,
                TrapVersion::V2c,
                TrapKind::Trap,
                "v2c trap".to_owned()
            ),
            (
                COMMUNITY_TARGET,
                TrapVersion::V2c,
                TrapKind::Inform,
                "v2c inform".to_owned()
            ),
            (
                USER_TARGET,
                TrapVersion::V3,
                TrapKind::Trap,
                "v3 trap".to_owned()
            ),
            (
                USER_TARGET,
                TrapVersion::V3,
                TrapKind::Inform,
                "v3 inform".to_owned()
            ),
        ]
    );
    assert_eq!(
        counts.no_target + counts.wrong_credential + counts.too_fast + counts.full + counts.closed,
        0
    );
    let kept = rig.kept();
    // The SNMPv1 trap in the form of SNMPv2 (RFC 3584 §3.1): enterprise.0.specific, and the agent
    // address and enterprise appended, without the community.
    assert_eq!(kept[0].1.trap_oid, "1.3.6.1.6.3.1.1.5.3");
    let v1_bindings: Vec<_> = kept[0]
        .1
        .bindings
        .iter()
        .map(|b| b.value.as_str())
        .collect();
    assert_eq!(
        v1_bindings,
        ["v1 trap", "127.0.0.1", "1.3.6.1.4.1.8072.2.3"]
    );
    assert!(kept.iter().all(|(_, t)| t.trap_oid == LINK_DOWN));
    assert!(
        kept.iter()
            .all(|(_, t)| !format!("{t:?}").contains(COMMUNITY))
    );
}

// Verifies: G-10, Q-4
#[test]
fn an_snmpv3_trap_with_a_wrong_key_is_dropped_and_counted_and_no_key_reaches_a_log() {
    let Some(rig) = Rig::start("wrong-key") else {
        return;
    };
    let log = rig.log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || log.clone())
        .finish();
    // The receiver logs on a thread of its own, so the subscriber is the process's; no other
    // test of this file sets one.
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let wrong = rig.v3("127.0.0.2", WRONG_PASSWORD, &[], "wrong key");
    assert!(succeeded(&wrong), "{}", stderr(&wrong));
    // An inform with the wrong key is not acknowledged.
    let inform = rig.v3("127.0.0.2", WRONG_PASSWORD, &["-Ci"], "wrong key inform");
    assert!(
        !succeeded(&inform),
        "an inform with a wrong key was acknowledged"
    );
    rig.counted(|c| c.wrong_credential >= 2);
    // The right key from the address of the target of a community is that target's credential
    // no more than another's.
    let elsewhere = rig.v3("127.0.0.1", AUTH_PASSWORD, &[], "other target");
    assert!(succeeded(&elsewhere), "{}", stderr(&elsewhere));
    let wrong_community = rig.v2c("127.0.0.1", "not-the-community", &[], "wrong community");
    assert!(succeeded(&wrong_community), "{}", stderr(&wrong_community));
    let counts = rig.counted(|c| c.wrong_credential >= 4);
    // A trap that passes after them shows that all came through the receiver before.
    let right = rig.v3("127.0.0.2", AUTH_PASSWORD, &[], "right key");
    assert!(succeeded(&right), "{}", stderr(&right));
    rig.counted(|c| c.kept == 1);
    assert_eq!(counts.kept, 0);
    assert_eq!(rig.payloads().len(), 1);
    assert_eq!(rig.payloads()[0].3, "right key");
    let text = rig.log.text();
    assert!(
        text.contains("async_snmp"),
        "the log took nothing of async-snmp:\n{text}"
    );
    for secret in [
        WRONG_PASSWORD,
        AUTH_PASSWORD,
        PRIV_PASSWORD,
        COMMUNITY,
        "not-the-community",
        USER,
    ] {
        assert!(!text.contains(secret), "a log holds a secret:\n{text}");
    }
}

// The second review of ticket 12 of the hub, nit 6: the receiver acknowledges an inform only where
// the intake queued its trap. The writer stops and drops the queue's end, so the intake judges the
// inform of the target and its credential right but cannot queue it, and counts it on a closed
// queue, not a full one (the third review, nit 5).
// Verifies: G-10, OPS-async-snmp-released-unpatched
#[test]
fn an_inform_the_intake_cannot_queue_is_not_acknowledged() {
    let Some(mut rig) = Rig::start("not-queued") else {
        return;
    };
    rig.stopping.store(true, Ordering::Release);
    rig.writer.take().unwrap().join().unwrap();
    let inform = rig.v2c("127.0.0.1", COMMUNITY, &["-Ci"], "not queued");
    assert!(
        !succeeded(&inform),
        "an inform whose trap was not queued was acknowledged"
    );
    let counts = rig.counted(|c| c.closed >= 1);
    assert_eq!(
        (
            counts.kept,
            counts.no_target,
            counts.wrong_credential,
            counts.full
        ),
        (0, 0, 0, 0)
    );
    assert!(rig.kept().is_empty());
}

// Verifies: G-10
#[test]
fn a_trap_from_an_address_that_is_no_target_is_dropped_and_counted() {
    let Some(rig) = Rig::start("no-target") else {
        return;
    };
    let trap = rig.v2c("127.0.0.3", COMMUNITY, &[], "no target");
    assert!(succeeded(&trap), "{}", stderr(&trap));
    let v3 = rig.v3("127.0.0.3", AUTH_PASSWORD, &[], "no target v3");
    assert!(succeeded(&v3), "{}", stderr(&v3));
    // An inform from there is not acknowledged.
    let inform = rig.v2c("127.0.0.3", COMMUNITY, &["-Ci"], "no target inform");
    assert!(
        !succeeded(&inform),
        "an inform from no target was acknowledged"
    );
    let counts = rig.counted(|c| c.no_target >= 3);
    assert_eq!((counts.kept, counts.wrong_credential), (0, 0));
    assert!(rig.kept().is_empty());
}

// The review of ticket 12 of the hub, must-fix 1: a node starts with no SNMPv3 user, since the hub
// hands it its targets once it runs. Once the targets name an SNMPv3 credential, a v3 inform and a
// v3 trap sent to the address the receiver started on are kept for their target, and the inform is
// acknowledged: the receiver takes the new users on the socket it holds, binding no other, and its
// engine restarts with the next boots.
// Verifies: G-10, OPS-systemd-passes-one-trap-socket
#[test]
fn snmpv3_traps_reach_the_same_address_once_the_targets_name_their_user() {
    let Some(rig) = Rig::start_with("users-later", false, "127.0.0.1:0") else {
        return;
    };
    assert_eq!(engine_boots(&rig.dir), 1);
    hand_over(&rig.known, user_credential());
    // The receiver looks for new users once a second. It stops the receiver of the old users
    // before it restarts the engine, so a datagram sent from then on waits in the socket for the
    // receiver of the new users. No SNMPv3 message goes out before: async-snmp logs the name of
    // an unknown user at DEBUG, which the log of the test of a wrong key would take.
    let deadline = Instant::now() + Duration::from_secs(30);
    while engine_boots(&rig.dir) < 2 {
        assert!(Instant::now() < deadline, "the receiver took no new users");
        std::thread::sleep(Duration::from_millis(20));
    }
    let inform = rig.v3("127.0.0.2", AUTH_PASSWORD, &["-Ci"], "v3 inform");
    assert!(
        succeeded(&inform),
        "the v3 inform to {} was not acknowledged: {}",
        rig.address,
        stderr(&inform)
    );
    let trap = rig.v3("127.0.0.2", AUTH_PASSWORD, &[], "v3 trap");
    assert!(succeeded(&trap), "{}", stderr(&trap));
    let counts = rig.counted(|c| c.kept == 2);
    assert_eq!(counts.wrong_credential + counts.no_target, 0);
    assert_eq!(
        rig.payloads(),
        [
            (
                USER_TARGET,
                TrapVersion::V3,
                TrapKind::Inform,
                "v3 inform".to_owned()
            ),
            (
                USER_TARGET,
                TrapVersion::V3,
                TrapKind::Trap,
                "v3 trap".to_owned()
            ),
        ]
    );
    assert_eq!(rig.receiver.as_ref().unwrap().local_addr(), rig.address);
    assert_eq!(engine_boots(&rig.dir), 2);
}

// The second review of ticket 12 of the hub, nit 4: a build of the receiver that keeps failing,
// here since the password of an SNMPv3 credential is too short to derive its keys from, raises the
// engine's boots once, not at every attempt; the build that then succeeds uses that engine.
// The test orders by the receiver's events. A second credential of the same user, with other keys,
// makes each attempt tell its user's name clash before it fails, so the lines count the attempts.
// A trap of SNMPv2c waits in the socket until a build succeeds, so its being kept tells that the
// processor of the right keys is built before the inform goes out.
// Verifies: G-10
#[test]
fn a_build_that_keeps_failing_raises_the_engines_boots_once() {
    let Some(rig) = Rig::start_with("failing-build", false, "127.0.0.1:0") else {
        return;
    };
    assert_eq!(engine_boots(&rig.dir), 1);
    let SnmpCredential::V3 {
        user,
        context,
        security:
            Security::AuthPriv {
                auth,
                privacy,
                priv_password,
                ..
            },
    } = user_credential()
    else {
        unreachable!("the credential of the user is of SNMPv3 with privacy");
    };
    let with_auth_password = |password: &str| SnmpCredential::V3 {
        user: user.clone(),
        context: context.clone(),
        security: Security::AuthPriv {
            auth,
            auth_password: Secret::new(password),
            privacy,
            priv_password: priv_password.clone(),
        },
    };
    let clash = Uuid::from_u128(0x30);
    let (mut credentials, mut targets) = handed(with_auth_password("short"));
    credentials.push(NamedCredential {
        uuid: clash,
        name: "clash".into(),
        credential: Arc::new(with_auth_password(WRONG_PASSWORD)),
    });
    targets.push(KnownTarget {
        uuid: Uuid::from_u128(0x4),
        target: Target {
            address: "127.0.0.4".parse().unwrap(),
            port: Some(161),
        },
        credential: clash,
        health: Health::Pending,
    });
    rig.known
        .set_credentials_and_targets(credentials, targets)
        .unwrap();
    // The first attempt and at least two more.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let text = rig.log.text();
        if text.matches("share an SNMPv3 user name").count() >= 3 {
            assert!(text.contains("cannot be derived"), "{text}");
            break;
        }
        assert!(Instant::now() < deadline, "the builds did not fail: {text}");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(engine_boots(&rig.dir), 2, "{}", rig.log.text());

    // No receiver runs while the builds fail, so the trap waits in the socket for the receiver
    // of the user's right keys, which the next attempt builds.
    hand_over(&rig.known, user_credential());
    let probe = rig.v2c("127.0.0.1", COMMUNITY, &[], "built");
    assert!(succeeded(&probe), "{}", stderr(&probe));
    rig.counted(|c| c.kept == 1);
    let inform = rig.v3("127.0.0.2", AUTH_PASSWORD, &["-Ci", "-t", "5"], "v3 inform");
    assert!(succeeded(&inform), "{}", stderr(&inform));
    rig.counted(|c| c.kept == 2);
    assert_eq!(
        rig.payloads(),
        [
            (
                COMMUNITY_TARGET,
                TrapVersion::V2c,
                TrapKind::Trap,
                "built".to_owned()
            ),
            (
                USER_TARGET,
                TrapVersion::V3,
                TrapKind::Inform,
                "v3 inform".to_owned()
            ),
        ]
    );
    assert_eq!(engine_boots(&rig.dir), 2);
    // The clash and the failed builds are logged without a secret of either credential.
    let text = rig.log.text();
    for secret in [
        WRONG_PASSWORD,
        AUTH_PASSWORD,
        PRIV_PASSWORD,
        COMMUNITY,
        USER,
    ] {
        assert!(!text.contains(secret), "a log holds a secret:\n{text}");
    }
}

// The second review of ticket 12 of the hub, nit 3: a receiver that binds an IPv6 address itself
// binds it for IPv4 too, whatever net.ipv6.bindv6only says, so an IPv4 inform to `[::]` is kept
// and acknowledged. A host without an IPv6 loopback cannot bind `[::]`, and the test says so.
// Verifies: G-10
#[test]
fn an_ipv4_inform_reaches_a_receiver_listening_on_the_ipv6_wildcard() {
    if std::net::UdpSocket::bind("[::1]:0").is_err() {
        eprintln!("this host has no IPv6 loopback: this test checks nothing");
        return;
    }
    let Some(rig) = Rig::start_with("dual-stack", true, "[::]:0") else {
        return;
    };
    let inform = rig.v2c("127.0.0.1", COMMUNITY, &["-Ci"], "over IPv4");
    assert!(succeeded(&inform), "{}", stderr(&inform));
    rig.counted(|c| c.kept == 1);
    assert_eq!(
        rig.payloads(),
        [(
            COMMUNITY_TARGET,
            TrapVersion::V2c,
            TrapKind::Inform,
            "over IPv4".to_owned()
        )]
    );
}
