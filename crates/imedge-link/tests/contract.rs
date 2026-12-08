//! The contract of the hub link (API-hub-link-drops-deleted-nodes, *Enforcement*): the compiled
//! schema keeps every field and message kind of each released version with its number and type, the
//! golden frames of each released version decode and encode back unchanged, and a frame over 64 MiB
//! is refused once its length arrives.
//!
//! A release records its version under `contract/v<major>/`: the descriptor set of the schema and
//! one golden frame per message kind. `IMEDGE_LINK_RECORD=1` writes the files of the current
//! version where they are missing, and never replaces one.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bytes::BytesMut;
use imedge_link::v1::field::Value;
use imedge_link::v1::{
    Action, Answer, AssignedCredential, AssignedTarget, Assignment, AssignmentTaken, Binding,
    Bindings, Buffer, Call, Candidate, ChangeEntry, Changes, Column, DeleteFile, DiscoveryJob,
    DiscoveryJobs, Done, DropDiscoveryJob, Field, FileState, FlushFile, ForgetFile, Gone, Health,
    HealthReport, Hello, ListDiscoveryJobs, ListScenarios, MetricStoreState, NodeTenant,
    OptionalValue, Origin, Ping, Position, ReadChanges, ReadDiscoveryJob, ReadFileState,
    ReadHealth, ReadSeries, ReadSummaries, ReadTraps, Refusal, RenderGraph, Row, RunScenario,
    ScenarioDefinition, ScenarioProperty, Scenarios, Sealed, Series, StartDiscovery, Statistic,
    StopDiscovery, Summaries, Summary, TrapBinding, TrapEntry, Traps, TriggerScenario, Walk,
    Welcome, answer, call, frame::Message, origin,
};
use imedge_link::v1::{
    CertificateRenewed, FailureKind, PastChange, PastChanges, ReadChangesBefore, RenewCertificate,
};
use imedge_link::v1::{
    Describe, Description, DiscoveryStream, ListScheduledDeletions, MetricStore, PendingUpdates,
    ReadPending, ReadTargetsHealth, RrdFile, RrdFiles, RrdtoolOutput, RunRrdtool, ScheduleDeletion,
    StreamDiscoveryJob, StreamedCandidate, TargetHealth, TargetsHealth, run_rrdtool,
};
use imedge_link::{DESCRIPTOR_SET, FRAME_AT_MOST, codec, decode, encode};
use prost::Message as _;
use prost_types::{DescriptorProto, FileDescriptorSet};
use tokio_util::codec::{Decoder as _, Encoder as _};

/// The directory of the released version `major`.
fn released(major: u32) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("contract/v{major}"))
}

/// Reads the recorded file `path`; where it is missing and `IMEDGE_LINK_RECORD=1`, records
/// `current` there first.
fn recorded(path: &Path, current: &[u8]) -> Vec<u8> {
    if !path.exists() && std::env::var_os("IMEDGE_LINK_RECORD").is_some_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, current).unwrap();
    }
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A public sealing key of the golden frames.
fn sealing_key() -> Vec<u8> {
    let mut sealing_key = vec![0x04];
    sealing_key.extend((1..=64).map(|i: u8| i.wrapping_mul(37)));
    sealing_key
}

/// The golden frames of version 1, by file name: one of each message kind.
fn golden_v1() -> Vec<(&'static str, Message)> {
    let sealing_key = sealing_key();
    let mut frames = vec![
        (
            "hello.bin",
            Message::Hello(Hello {
                versions: vec![1],
                node: hex16("0b7c8e7e5f3a4c1d9e2f3a4b5c6d7e8f"),
                name: "edge-01".into(),
                program_version: "0.1.0".into(),
                sealing_key: sealing_key.clone(),
                kinds: Vec::new(),
            }),
        ),
        (
            "welcome.bin",
            Message::Welcome(Welcome {
                version: 1,
                kinds: Vec::new(),
            }),
        ),
        (
            "refusal.bin",
            Message::Refusal(Refusal {
                reason: "the name edge-01 is held by another node".into(),
            }),
        ),
        ("ping.bin", Message::Ping(Ping {})),
        (
            "read_changes.bin",
            Message::ReadChanges(ReadChanges {
                id: 7,
                deadline_ms: 60_000,
                after: Some(position(1_795_293_387_319, 2)),
                entries_at_most: 10_000,
                bytes_at_most: 16 * 1024 * 1024,
            }),
        ),
        (
            "changes.bin",
            Message::Changes(Changes {
                id: 7,
                entries: vec![
                    ChangeEntry {
                        position: Some(position(1_795_293_387_320, 0)),
                        target: hex16("7a7a7a7a7a7a47a787a77a7a7a7a7a7a"),
                        action: Action::Create.into(),
                        record_type: "interface_config".into(),
                        key: vec![field("if_index", Value::Integer(3))],
                        fields: vec![
                            field("speed", Value::WideInteger("18446744073709551615".into())),
                            field("xff", Value::Float(0.5)),
                            field("promiscuous", Value::Boolean(false)),
                            field("name", Value::Text("eth0".into())),
                            field("mac", Value::Octets(vec![0, 0x1b, 0x21, 0xaa, 0xbb, 0xcc])),
                        ],
                        checksum: (0..20).collect(),
                    },
                    ChangeEntry {
                        position: Some(position(1_795_293_387_320, 1)),
                        target: hex16("7a7a7a7a7a7a47a787a77a7a7a7a7a7a"),
                        action: Action::Delete.into(),
                        record_type: "interface_config".into(),
                        key: vec![field("if_index", Value::Integer(-4))],
                        fields: Vec::new(),
                        checksum: Vec::new(),
                    },
                ],
                gone: None,
            }),
        ),
        (
            "changes_gone.bin",
            Message::Changes(Changes {
                id: 8,
                entries: Vec::new(),
                gone: Some(Gone {
                    kept_above: Some(position(1_795_293_000_000, 0)),
                }),
            }),
        ),
    ];
    frames.extend(golden_v1_assignment());
    frames.extend(golden_v1_calls());
    frames.extend(golden_v1_traps());
    frames.extend(golden_v1_further_calls());
    frames.extend(golden_v1_local_socket_calls());
    frames.extend(golden_v1_renewal());
    frames
}

/// The golden frames of the renewal of a node's certificate that version 1 added
/// (API-node-renews-over-hub-link): a hello and a welcome that name its kind, the request, the
/// renewed certificate, a refusal, and a refusal for good.
fn golden_v1_renewal() -> Vec<(&'static str, Message)> {
    let renewed = |certificate: &str, refused: &str| {
        Message::CertificateRenewed(CertificateRenewed {
            id: 3,
            certificate: certificate.into(),
            refused: refused.into(),
            enroll_again: false,
        })
    };
    vec![
        (
            "hello_renewal.bin",
            Message::Hello(Hello {
                versions: vec![1],
                node: hex16("0b7c8e7e5f3a4c1d9e2f3a4b5c6d7e8f"),
                name: "edge-01".into(),
                program_version: "0.1.0".into(),
                sealing_key: sealing_key(),
                kinds: vec![7, 9, 11, 13, 15],
            }),
        ),
        (
            "welcome_renewal.bin",
            Message::Welcome(Welcome {
                version: 1,
                kinds: vec![15],
            }),
        ),
        (
            "renew_certificate.bin",
            Message::RenewCertificate(RenewCertificate {
                id: 3,
                deadline_ms: 30_000,
                certificate_request: "-----BEGIN CERTIFICATE REQUEST-----\nMIIB\n\
                                      -----END CERTIFICATE REQUEST-----\n"
                    .into(),
            }),
        ),
        (
            "certificate_renewed.bin",
            renewed(
                "-----BEGIN CERTIFICATE-----\nMIIC\n-----END CERTIFICATE-----\n",
                "",
            ),
        ),
        (
            "certificate_renewed_refused.bin",
            renewed(
                "",
                "the request names the node 0b7c8e7e-5f3a-4c1d-9e2f-3a4b5c6d7e90, the link's \
                 certificate the node 0b7c8e7e-5f3a-4c1d-9e2f-3a4b5c6d7e8f",
            ),
        ),
        (
            "certificate_renewed_enroll_again.bin",
            Message::CertificateRenewed(CertificateRenewed {
                id: 3,
                certificate: String::new(),
                refused: "the link's certificate is not the one the hub issued last for the node \
                          0b7c8e7e-5f3a-4c1d-9e2f-3a4b5c6d7e8f; the node must enroll again with a \
                          new token"
                    .into(),
                enroll_again: true,
            }),
        ),
    ]
}

/// The golden frames of the trap stream that version 1 added: a hello that names its kind, a read,
/// an answer with a trap, the answer that the node dropped traps after the position, and the
/// refusal of a hub the node does not follow.
fn golden_v1_traps() -> Vec<(&'static str, Message)> {
    let answer = |id: u64, traps: Vec<TrapEntry>, gone: Option<Gone>, refused: &str| {
        Message::Traps(Traps {
            id,
            traps,
            gone,
            refused: refused.into(),
        })
    };
    vec![
        (
            "hello_traps.bin",
            Message::Hello(Hello {
                versions: vec![1],
                node: hex16("0b7c8e7e5f3a4c1d9e2f3a4b5c6d7e8f"),
                name: "edge-01".into(),
                program_version: "0.1.0".into(),
                sealing_key: sealing_key(),
                kinds: vec![7, 9, 11, 13],
            }),
        ),
        (
            "read_traps.bin",
            Message::ReadTraps(ReadTraps {
                id: 9,
                deadline_ms: 60_000,
                after: Some(position(1_795_293_387_319, 0)),
                traps_at_most: 10_000,
                bytes_at_most: 1_048_576,
            }),
        ),
        (
            "traps.bin",
            answer(
                9,
                vec![TrapEntry {
                    position: Some(position(1_795_293_390_000, 1)),
                    target: hex16("7a7a7a7a7a7a47a787a77a7a7a7a7a7a"),
                    received_ms: 1_795_293_390_000,
                    source: "192.0.2.7".into(),
                    snmp_version: "v2c".into(),
                    kind: "trap".into(),
                    trap_oid: "1.3.6.1.6.3.1.1.5.3".into(),
                    uptime: 123_456,
                    bindings: vec![TrapBinding {
                        oid: "1.3.6.1.2.1.2.2.1.1.7".into(),
                        r#type: "integer".into(),
                        value: "7".into(),
                    }],
                    cut: false,
                }],
                None,
                "",
            ),
        ),
        (
            "traps_gone.bin",
            answer(
                10,
                Vec::new(),
                Some(Gone {
                    kept_above: Some(position(1_795_293_000_000, 4)),
                }),
                "",
            ),
        ),
        (
            "traps_refused.bin",
            answer(11, Vec::new(), None, "the node follows another hub"),
        ),
    ]
}

/// The golden frames of the calls and the health that version 1 added: a hello that names their
/// kinds, an assignment that names the node's tenant, a call of each operation, an answer of each
/// result, and the question for the health with its report.
#[allow(
    clippy::too_many_lines,
    reason = "one frame of each kind, as the contract records them"
)]
fn golden_v1_calls() -> Vec<(&'static str, Message)> {
    let store = hex16("5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e10");
    let credential = hex16("7c2e4a103b5d4e6f8a9b0c1d2e3f4a02");
    let call = |id: u64, operation| {
        Message::Call(Call {
            id,
            deadline_ms: 30_000,
            origin: Some(Origin {
                kind: origin::Kind::Token.into(),
                tenant: hex16("0d0e0a0d0b0e4e0f8a0a0b0c0d0e0f10"),
                id: "3f1a2b3c-4d5e-4f60-8172-8394a5b6c7d8".into(),
            }),
            operation: Some(operation),
        })
    };
    let answer = |id: u64, result| {
        Message::Answer(Answer {
            id,
            result: Some(result),
            ..Default::default()
        })
    };
    let job = DiscoveryJob {
        job: 40_001,
        state: "finished".into(),
        started_ms: 1_795_293_387_000,
        ended_ms: 1_795_293_397_000,
        sent: 254,
        results: 1,
        duration_ms: 0,
        bytes: 0,
        candidates: vec![Candidate {
            peer: "192.0.2.7:161".into(),
            credential: credential.clone(),
            label: "switch-01 (Linux 6.1)".into(),
        }],
    };
    vec![
        (
            "hello_calls.bin",
            Message::Hello(Hello {
                versions: vec![1],
                node: hex16("0b7c8e7e5f3a4c1d9e2f3a4b5c6d7e8f"),
                name: "edge-01".into(),
                program_version: "0.1.0".into(),
                sealing_key: sealing_key(),
                kinds: vec![7, 9, 11],
            }),
        ),
        (
            "assignment_tenant.bin",
            Message::Assignment(Assignment {
                generation: 1_795_293_387_322,
                targets: Vec::new(),
                credentials: Vec::new(),
                tenant: Some(NodeTenant {
                    tenant: hex16("0d0e0a0d0b0e4e0f8a0a0b0c0d0e0f10"),
                }),
            }),
        ),
        (
            "call_read_series.bin",
            call(
                1,
                call::Operation::ReadSeries(ReadSeries {
                    store: store.clone(),
                    file: "5b/5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e11.rrd".into(),
                    data_sources: vec!["ifInOctets".into(), "ifOutOctets".into()],
                    functions: vec!["AVERAGE".into(), "MAX".into()],
                    start: 1_795_200_000,
                    end: 1_795_286_400,
                    rows: 1_000,
                }),
            ),
        ),
        (
            "call_render_graph.bin",
            call(
                2,
                call::Operation::RenderGraph(RenderGraph {
                    store: store.clone(),
                    file: "5b/5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e11.rrd".into(),
                    data_sources: vec!["ifInOctets".into()],
                    function: "AVERAGE".into(),
                    start: 1_795_200_000,
                    end: 1_795_286_400,
                    width: 800,
                    height: 200,
                }),
            ),
        ),
        (
            "call_list_discovery_jobs.bin",
            call(3, call::Operation::ListDiscoveryJobs(ListDiscoveryJobs {})),
        ),
        (
            "call_read_discovery_job.bin",
            call(
                4,
                call::Operation::ReadDiscoveryJob(ReadDiscoveryJob { job: 40_001 }),
            ),
        ),
        (
            "call_start_discovery.bin",
            call(
                5,
                call::Operation::StartDiscovery(StartDiscovery {
                    credential: credential.clone(),
                    seed: "192.0.2.1-254".into(),
                }),
            ),
        ),
        (
            "call_stop_discovery.bin",
            call(
                6,
                call::Operation::StopDiscovery(StopDiscovery { job: 40_001 }),
            ),
        ),
        (
            "call_flush_file.bin",
            call(
                7,
                call::Operation::FlushFile(FlushFile {
                    store,
                    file: "5b/5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e11.rrd".into(),
                }),
            ),
        ),
        (
            "answer_series.bin",
            answer(
                1,
                answer::Result::Series(Series {
                    start: 1_795_200_000,
                    step: 300,
                    columns: vec![Column {
                        data_source: "ifInOctets".into(),
                        function: "AVERAGE".into(),
                    }],
                    rows: vec![
                        Row {
                            values: vec![OptionalValue { value: Some(1.5) }],
                        },
                        Row {
                            values: vec![OptionalValue { value: None }],
                        },
                    ],
                }),
            ),
        ),
        (
            "answer_image.bin",
            answer(2, answer::Result::Image(b"\x89PNG\r\n\x1a\n".to_vec())),
        ),
        (
            "answer_discovery_jobs.bin",
            answer(
                3,
                answer::Result::DiscoveryJobs(DiscoveryJobs {
                    jobs: vec![DiscoveryJob {
                        candidates: Vec::new(),
                        ..job.clone()
                    }],
                }),
            ),
        ),
        (
            "answer_discovery_job.bin",
            answer(4, answer::Result::DiscoveryJob(job)),
        ),
        (
            "answer_started.bin",
            answer(5, answer::Result::Started(40_001)),
        ),
        (
            "answer_stopped.bin",
            answer(6, answer::Result::Stopped(true)),
        ),
        (
            "answer_flushed.bin",
            answer(7, answer::Result::Flushed(Done {})),
        ),
        (
            "answer_refused.bin",
            answer(
                8,
                answer::Result::Refused(
                    "the call's origin names another tenant than the node's".into(),
                ),
            ),
        ),
        (
            "answer_failed.bin",
            answer(
                9,
                answer::Result::Failed("the store reads no series".into()),
            ),
        ),
        (
            "read_health.bin",
            Message::ReadHealth(ReadHealth { id: 10 }),
        ),
        (
            "health_report.bin",
            Message::HealthReport(HealthReport {
                id: 10,
                program_version: "0.1.0".into(),
                buffers: vec![Buffer {
                    name: "measurements".into(),
                    used: 12,
                    capacity: 100_000,
                    dropped: 0,
                }],
                metric_stores: vec![MetricStoreState {
                    store: hex16("5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e10"),
                    name: "snmp".into(),
                    files: 1_024,
                    scheduled_deletions: 2,
                }],
            }),
        ),
    ]
}

/// The golden frames of the further operations of a call that version 1 added with ticket 25 of
/// the hub, and of their answers: the state, the summaries, the forget, and the delete of a file,
/// the drop of a discovery job, the walk, the run, and the poll of a scenario, and the scenarios.
#[allow(
    clippy::too_many_lines,
    reason = "one golden frame of each operation and each result, as the frames of ticket 09"
)]
fn golden_v1_further_calls() -> Vec<(&'static str, Message)> {
    let store = hex16("5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e10");
    let file = "5b/5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e11.rrd";
    let call = |id: u64, operation| {
        Message::Call(Call {
            id,
            deadline_ms: 30_000,
            origin: Some(Origin {
                kind: origin::Kind::Token.into(),
                tenant: hex16("0d0e0a0d0b0e4e0f8a0a0b0c0d0e0f10"),
                id: "3f1a2b3c-4d5e-4f60-8172-8394a5b6c7d8".into(),
            }),
            operation: Some(operation),
        })
    };
    let answer = |id: u64, result| {
        Message::Answer(Answer {
            id,
            result: Some(result),
            ..Default::default()
        })
    };
    vec![
        (
            "call_read_file_state.bin",
            call(
                11,
                call::Operation::ReadFileState(ReadFileState {
                    store: store.clone(),
                    file: file.into(),
                    archive: 2,
                }),
            ),
        ),
        (
            "call_read_summaries.bin",
            call(
                12,
                call::Operation::ReadSummaries(ReadSummaries {
                    store: store.clone(),
                    file: file.into(),
                    data_sources: vec!["ifInOctets".into()],
                    start: 1_795_200_000,
                    end: 1_795_286_400,
                }),
            ),
        ),
        (
            "call_forget_file.bin",
            call(
                13,
                call::Operation::ForgetFile(ForgetFile {
                    store: store.clone(),
                    file: file.into(),
                    flush: true,
                }),
            ),
        ),
        (
            "call_delete_file.bin",
            call(
                14,
                call::Operation::DeleteFile(DeleteFile {
                    store,
                    file: file.into(),
                }),
            ),
        ),
        (
            "call_drop_discovery_job.bin",
            call(
                15,
                call::Operation::DropDiscoveryJob(DropDiscoveryJob { job: 40_001 }),
            ),
        ),
        (
            "call_walk.bin",
            call(
                16,
                call::Operation::Walk(Walk {
                    target: hex16("7a7a7a7a7a7a47a787a77a7a7a7a7a7a"),
                    oid: "1.3.6.1.2.1.1".into(),
                    after: "1.3.6.1.2.1.1.4.0".into(),
                    limit: 100,
                }),
            ),
        ),
        (
            "call_run_scenario.bin",
            call(
                17,
                call::Operation::RunScenario(RunScenario {
                    target: hex16("7a7a7a7a7a7a47a787a77a7a7a7a7a7a"),
                    scenario: "system-info".into(),
                }),
            ),
        ),
        (
            "call_trigger_scenario.bin",
            call(
                18,
                call::Operation::TriggerScenario(TriggerScenario {
                    target: hex16("7a7a7a7a7a7a47a787a77a7a7a7a7a7a"),
                    scenario: "system-info".into(),
                    delay: 1,
                }),
            ),
        ),
        (
            "call_list_scenarios.bin",
            call(19, call::Operation::ListScenarios(ListScenarios {})),
        ),
        (
            "answer_file_state.bin",
            answer(
                11,
                answer::Result::FileState(FileState {
                    first: 1_795_100_000,
                    last: 1_795_286_400,
                    pending: vec!["1795286460:12:34".into()],
                }),
            ),
        ),
        (
            "answer_summaries.bin",
            answer(
                12,
                answer::Result::Summaries(Summaries {
                    summaries: vec![Summary {
                        file: file.into(),
                        data_source: "ifInOctets".into(),
                        statistics: vec![Statistic {
                            name: "max".into(),
                            value: 1_250.5,
                        }],
                    }],
                }),
            ),
        ),
        (
            "answer_forgotten.bin",
            answer(13, answer::Result::Forgotten(true)),
        ),
        (
            "answer_deleted.bin",
            answer(14, answer::Result::Deleted(Done {})),
        ),
        (
            "answer_dropped.bin",
            answer(15, answer::Result::Dropped(true)),
        ),
        (
            "answer_bindings.bin",
            answer(
                16,
                answer::Result::Bindings(Bindings {
                    bindings: vec![
                        Binding {
                            oid: "1.3.6.1.2.1.1.5.0".into(),
                            r#type: "octet-string".into(),
                            octets: b"edge-01".to_vec(),
                            ..Binding::default()
                        },
                        Binding {
                            oid: "1.3.6.1.2.1.1.3.0".into(),
                            r#type: "time-ticks".into(),
                            number: 123_456,
                            ..Binding::default()
                        },
                    ],
                    more: true,
                }),
            ),
        ),
        (
            "answer_triggered.bin",
            answer(18, answer::Result::Triggered(Done {})),
        ),
        (
            "answer_scenarios.bin",
            answer(
                19,
                answer::Result::Scenarios(Scenarios {
                    scenarios: vec![ScenarioDefinition {
                        uuid: hex16("6b7c8d9e0f1a4b2c8d3e4f5a6b7c8d9e"),
                        name: "system-info".into(),
                        interval: 900,
                        walks: false,
                        properties: vec![ScenarioProperty {
                            name: "system-name".into(),
                            oid: "1.3.6.1.2.1.1.5.0".into(),
                            kind: "text".into(),
                        }],
                    }],
                }),
            ),
        ),
    ]
}

/// The golden frames of the operations of a call that version 1 added with ticket 19 of the hub
/// for the compat RPC of the hub's local socket, and of their answers: the description of the
/// node, the pending updates of a file, an rrdtool command, the files scheduled for deletion and
/// their schedule, the health of the targets, and the stream of a discovery job.
#[allow(
    clippy::too_many_lines,
    reason = "one golden frame of each operation and each result, as the frames of ticket 25"
)]
fn golden_v1_local_socket_calls() -> Vec<(&'static str, Message)> {
    let store = hex16("5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e10");
    let file = "5b/5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e11.rrd";
    let call = |id: u64, operation| {
        Message::Call(Call {
            id,
            deadline_ms: 30_000,
            origin: Some(Origin {
                kind: origin::Kind::LocalSocket.into(),
                tenant: Vec::new(),
                id: "the local socket".into(),
            }),
            operation: Some(operation),
        })
    };
    let answer = |id: u64, result| {
        Message::Answer(Answer {
            id,
            result: Some(result),
            ..Default::default()
        })
    };
    let rrd_file = RrdFile {
        uuid: hex16("5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e11"),
        filename: file.into(),
        device: "5b1c3f4e-8d2a-4c1b-9e7f-0a1b2c3d4e02".into(),
        metric: "if_traffic".into(),
        instance: Some("1".into()),
        tags: "[]".into(),
    };
    let job = DiscoveryJob {
        job: 40_001,
        state: "running".into(),
        started_ms: 1_795_293_387_000,
        ended_ms: 0,
        sent: 254,
        results: 1,
        candidates: Vec::new(),
        duration_ms: 10_000,
        bytes: 12_446,
    };
    vec![
        (
            "call_describe.bin",
            call(20, call::Operation::Describe(Describe {})),
        ),
        (
            "call_read_pending.bin",
            call(
                21,
                call::Operation::ReadPending(ReadPending {
                    store: store.clone(),
                    file: file.into(),
                }),
            ),
        ),
        (
            "call_run_rrdtool.bin",
            call(
                22,
                call::Operation::RunRrdtool(RunRrdtool {
                    store: store.clone(),
                    kind: run_rrdtool::Kind::Graph.into(),
                    command: format!(
                        "graphv - --start 1795200000 DEF:a={file}:ds0:AVERAGE LINE1:a"
                    ),
                }),
            ),
        ),
        (
            "call_schedule_deletion.bin",
            call(
                23,
                call::Operation::ScheduleDeletion(ScheduleDeletion {
                    store: store.clone(),
                    files: vec![rrd_file.clone()],
                }),
            ),
        ),
        (
            "call_list_scheduled_deletions.bin",
            call(
                24,
                call::Operation::ListScheduledDeletions(ListScheduledDeletions { store }),
            ),
        ),
        (
            "call_read_targets_health.bin",
            call(25, call::Operation::ReadTargetsHealth(ReadTargetsHealth {})),
        ),
        (
            "call_stream_discovery_job.bin",
            call(
                26,
                call::Operation::StreamDiscoveryJob(StreamDiscoveryJob {
                    job: 40_001,
                    last: false,
                    after: Some(position(1_795_293_390_000, 0)),
                    block_ms: 1_000,
                }),
            ),
        ),
        (
            "call_read_changes_before.bin",
            call(
                27,
                call::Operation::ReadChangesBefore(ReadChangesBefore {
                    before: Some(position(u64::MAX, u64::MAX)),
                    changes_at_most: 1_000,
                }),
            ),
        ),
        (
            "answer_description.bin",
            answer(
                20,
                answer::Result::Description(Description {
                    name: "edge-01".into(),
                    host: "edge-01.example.com".into(),
                    role: "edge".into(),
                    listeners: vec!["0.0.0.0:5661".into()],
                    connections: vec!["hub.example.com:5661".into()],
                    linked: vec![hex16("0a4e255a3b494f9c94581bda73ade4cf")],
                    stores: vec![MetricStore {
                        uuid: hex16("5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e10"),
                        name: "snmp".into(),
                        path: "/var/lib/imedge/metrics".into(),
                    }],
                }),
            ),
        ),
        (
            "answer_pending.bin",
            answer(
                21,
                answer::Result::Pending(PendingUpdates {
                    updates: vec!["1795293480:12:34".into()],
                }),
            ),
        ),
        (
            "answer_rrdtool.bin",
            answer(
                22,
                answer::Result::Rrdtool(RrdtoolOutput {
                    output: b"graph_width = 200\nimage = BLOB_SIZE:28412\n".to_vec(),
                    seconds: 0.0125,
                }),
            ),
        ),
        (
            "answer_scheduled.bin",
            answer(23, answer::Result::Scheduled(Done {})),
        ),
        (
            "answer_scheduled_deletions.bin",
            answer(
                24,
                answer::Result::ScheduledDeletions(RrdFiles {
                    files: vec![rrd_file],
                }),
            ),
        ),
        (
            "answer_targets_health.bin",
            answer(
                25,
                answer::Result::TargetsHealth(TargetsHealth {
                    targets: vec![TargetHealth {
                        target: hex16("5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e02"),
                        health: Health::Reachable.into(),
                    }],
                }),
            ),
        ),
        (
            "answer_discovery_stream.bin",
            answer(
                26,
                answer::Result::DiscoveryStream(DiscoveryStream {
                    job: Some(job),
                    entries: vec![StreamedCandidate {
                        position: Some(position(1_795_293_391_000, 0)),
                        candidate: Some(Candidate {
                            peer: "192.0.2.7:161".into(),
                            credential: hex16("5b1c3f4e8d2a4c1b9e7f0a1b2c3d4e01"),
                            label: "switch-01 (Linux 6.1)".into(),
                        }),
                    }],
                }),
            ),
        ),
        (
            "answer_past_changes.bin",
            answer(
                27,
                answer::Result::PastChanges(PastChanges {
                    changes: vec![PastChange {
                        entry: Some(ChangeEntry {
                            position: Some(position(1_795_293_387_320, 2)),
                            target: hex16("7a7a7a7a7a7a47a787a77a7a7a7a7a7a"),
                            action: Action::Update.into(),
                            record_type: "interface_config".into(),
                            key: vec![field("if_index", Value::Integer(3))],
                            fields: vec![field("name", Value::Text("eth1".into()))],
                            checksum: (20..40).collect(),
                        }),
                        had_previous: true,
                        previous: vec![field("name", Value::Text("eth0".into()))],
                    }],
                }),
            ),
        ),
        (
            "answer_no_answer.bin",
            Message::Answer(Answer {
                id: 28,
                result: Some(answer::Result::Failed("192.0.2.5:161: no answer".into())),
                failure: FailureKind::NoAnswer.into(),
            }),
        ),
        (
            "answer_address_not_allowed.bin",
            Message::Answer(Answer {
                id: 29,
                result: Some(answer::Result::Refused(
                    "192.0.2.5 lies outside the networks the node may send a credential to".into(),
                )),
                failure: FailureKind::AddressNotAllowed.into(),
            }),
        ),
    ]
}

/// The golden frames of the assignment that version 1 added: a hello that names its kind, the
/// assignment, and its acknowledgement.
fn golden_v1_assignment() -> Vec<(&'static str, Message)> {
    let sealing_key = sealing_key();
    vec![
        (
            "hello_kinds.bin",
            Message::Hello(Hello {
                versions: vec![1],
                node: hex16("0b7c8e7e5f3a4c1d9e2f3a4b5c6d7e8f"),
                name: "edge-01".into(),
                program_version: "0.1.0".into(),
                sealing_key: sealing_key.clone(),
                kinds: vec![7],
            }),
        ),
        (
            "assignment.bin",
            Message::Assignment(Assignment {
                generation: 1_795_293_387_321,
                targets: vec![AssignedTarget {
                    target: hex16("7a7a7a7a7a7a47a787a77a7a7a7a7a7a"),
                    address: "192.0.2.7".into(),
                    port: 161,
                    credential: hex16("7c2e4a103b5d4e6f8a9b0c1d2e3f4a02"),
                    health: Health::Reachable.into(),
                }],
                credentials: vec![AssignedCredential {
                    credential: hex16("7c2e4a103b5d4e6f8a9b0c1d2e3f4a02"),
                    name: "secure".into(),
                    snmp_version: "3".into(),
                    security_level: "authPriv".into(),
                    user: "monitor".into(),
                    auth_protocol: "sha256".into(),
                    priv_protocol: "aes128".into(),
                    community: None,
                    auth_key: Some(Sealed {
                        encapsulated_key: sealing_key.clone(),
                        ciphertext: (0..32).collect(),
                    }),
                    priv_key: Some(Sealed {
                        encapsulated_key: sealing_key,
                        ciphertext: (32..64).collect(),
                    }),
                }],
                tenant: None,
            }),
        ),
        (
            "assignment_taken.bin",
            Message::AssignmentTaken(AssignmentTaken {
                generation: 1_795_293_387_321,
                applied: false,
                reason: "the node follows another hub".into(),
            }),
        ),
    ]
}

fn position(ms: u64, seq: u64) -> Position {
    Position { ms, seq }
}

fn field(name: &str, value: Value) -> Field {
    Field {
        name: name.into(),
        value: Some(value),
    }
}

fn hex16(text: &str) -> Vec<u8> {
    (0..16)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// A whole frame as the codec writes it: the length, then the payload.
fn framed(message: Message) -> Vec<u8> {
    let mut out = BytesMut::new();
    codec().encode(encode(message), &mut out).unwrap();
    out.to_vec()
}

// Verifies: API-hub-link-drops-deleted-nodes, OPS-hub-link-crates-chosen
// Verifies: API-node-renews-over-hub-link
#[test]
fn the_golden_frames_of_version_1_decode_and_encode_back_unchanged() {
    for (name, expected) in golden_v1() {
        let bytes = recorded(
            &released(1).join("frames").join(name),
            &framed(expected.clone()),
        );
        let mut buffer = BytesMut::from(&bytes[..]);
        let payload = codec()
            .decode(&mut buffer)
            .unwrap()
            .unwrap_or_else(|| panic!("{name} holds a whole frame"));
        assert!(buffer.is_empty(), "{name} holds one frame");
        let message = decode(&payload).unwrap();
        assert_eq!(message.as_ref(), Some(&expected), "{name}");
        assert_eq!(
            framed(message.unwrap()),
            bytes,
            "{name} encodes back unchanged"
        );
    }
}

// A message kind a later minor version adds arrives at this build as a frame without a message,
// which the receiver ignores (API-hub-link-drops-deleted-nodes §5).
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn a_message_kind_this_build_does_not_know_is_none() {
    // Field 100 of Frame, length-delimited, holding an empty message; 15 and 16 are the renewal's
    // now.
    assert_eq!(decode(&[0xa2, 0x06, 0x00]).unwrap(), None);
    assert!(
        decode(&[0x0a, 0x05, 0x01]).is_err(),
        "a cut hello is no frame"
    );
}

// Verifies: API-hub-link-drops-deleted-nodes, OPS-hub-link-crates-chosen
#[test]
fn a_frame_over_64_mib_is_refused_once_its_length_arrives() {
    let over = u32::try_from(FRAME_AT_MOST + 1).unwrap();
    let mut buffer = BytesMut::from(&over.to_be_bytes()[..]);
    assert!(
        codec().decode(&mut buffer).is_err(),
        "the length alone ends it"
    );

    let most = u32::try_from(FRAME_AT_MOST).unwrap();
    let mut buffer = BytesMut::from(&most.to_be_bytes()[..]);
    assert_eq!(
        codec().decode(&mut buffer).unwrap(),
        None,
        "64 MiB waits for its payload"
    );
}

/// Every message of a descriptor set by its full name, nested ones included, with its fields by
/// number and its reserved numbers; and every enum value by enum and number.
#[derive(Debug, Default)]
struct Schema {
    messages: BTreeMap<String, Kind>,
    enums: BTreeMap<String, BTreeMap<i32, String>>,
}

/// What a reader relies on of a field: its name, type, type name, label, and whether it belongs
/// to a oneof.
type Shape = (String, Option<i32>, String, Option<i32>, bool);

#[derive(Debug, Default)]
struct Kind {
    /// The shape of each field, by its number.
    fields: BTreeMap<i32, Shape>,
    reserved: Vec<(i32, i32)>,
}

impl Schema {
    fn of(set: &FileDescriptorSet) -> Self {
        let mut schema = Schema::default();
        for file in &set.file {
            let scope = format!(".{}", file.package());
            for message in &file.message_type {
                schema.add(&scope, message);
            }
            for e in &file.enum_type {
                schema.add_enum(&scope, e);
            }
        }
        schema
    }

    fn add(&mut self, scope: &str, message: &DescriptorProto) {
        let name = format!("{scope}.{}", message.name());
        let kind = Kind {
            fields: message
                .field
                .iter()
                .map(|f| {
                    let shape = (
                        f.name().to_owned(),
                        f.r#type,
                        f.type_name().to_owned(),
                        f.label,
                        f.oneof_index.is_some(),
                    );
                    (f.number(), shape)
                })
                .collect(),
            reserved: message
                .reserved_range
                .iter()
                .map(|r| (r.start(), r.end()))
                .collect(),
        };
        for nested in &message.nested_type {
            self.add(&name, nested);
        }
        for e in &message.enum_type {
            self.add_enum(&name, e);
        }
        self.messages.insert(name, kind);
    }

    fn add_enum(&mut self, scope: &str, e: &prost_types::EnumDescriptorProto) {
        let values = e
            .value
            .iter()
            .map(|v| (v.number(), v.name().to_owned()))
            .collect();
        self.enums.insert(format!("{scope}.{}", e.name()), values);
    }
}

/// Every change from the released schema `released` to `compiled` that breaks a reader within a
/// major version: a message kind, field, or enum value removed, a field renumbered or retyped, and
/// a reserved number reused (API-hub-link-drops-deleted-nodes §5).
fn breaks(released: &FileDescriptorSet, compiled: &FileDescriptorSet) -> Vec<String> {
    let (old, new) = (Schema::of(released), Schema::of(compiled));
    let mut found = Vec::new();
    for (name, kind) in &old.messages {
        let Some(now) = new.messages.get(name) else {
            found.push(format!("the message {name} is removed"));
            continue;
        };
        for (number, shape) in &kind.fields {
            match now.fields.get(number) {
                None => found.push(format!(
                    "{name}: the field {} ({number}) is removed",
                    shape.0
                )),
                Some(current) if current != shape => found.push(format!(
                    "{name}: the field {number} was {shape:?} and is {current:?}"
                )),
                Some(_) => {}
            }
        }
        for number in now.fields.keys() {
            if kind.reserved.iter().any(|(s, e)| (*s..*e).contains(number)) {
                found.push(format!("{name}: the reserved number {number} is reused"));
            }
        }
    }
    for (name, values) in &old.enums {
        let now = new.enums.get(name);
        for (number, value) in values {
            if now.and_then(|n| n.get(number)) != Some(value) {
                found.push(format!(
                    "{name}: the value {value} ({number}) is removed or renamed"
                ));
            }
        }
    }
    found
}

fn compiled() -> FileDescriptorSet {
    FileDescriptorSet::decode(DESCRIPTOR_SET).unwrap()
}

// Verifies: API-hub-link-drops-deleted-nodes, OPS-hub-link-crates-chosen
#[test]
fn the_compiled_schema_keeps_every_released_version() {
    let current = compiled();
    let path = released(1).join("descriptor_set.binpb");
    let release = FileDescriptorSet::decode(&recorded(&path, DESCRIPTOR_SET)[..]).unwrap();
    assert!(
        Schema::of(&release)
            .messages
            .contains_key(".imedge.link.v1.Hello")
    );
    assert_eq!(breaks(&release, &current), Vec::<String>::new());
}

/// The message `name` of the package of a descriptor set.
fn message<'a>(set: &'a mut FileDescriptorSet, name: &str) -> &'a mut DescriptorProto {
    set.file[0]
        .message_type
        .iter_mut()
        .find(|m| m.name() == name)
        .unwrap()
}

// The comparison finds each change that breaks a reader, and lets an added field pass.
// Verifies: API-hub-link-drops-deleted-nodes
#[test]
fn the_comparison_finds_each_breaking_change() {
    let release = compiled();
    let mut added = compiled();
    let mut field = message(&mut added, "Hello").field[0].clone();
    field.name = Some("added".into());
    field.number = Some(99);
    message(&mut added, "Hello").field.push(field);
    assert!(
        breaks(&release, &added).is_empty(),
        "an added field breaks nothing"
    );

    let mut renumbered = compiled();
    message(&mut renumbered, "Welcome").field[0].number = Some(2);
    assert_eq!(breaks(&release, &renumbered).len(), 1, "renumbered");

    let mut retyped = compiled();
    message(&mut retyped, "Welcome").field[0].r#type = Some(9);
    assert_eq!(breaks(&release, &retyped).len(), 1, "retyped");

    let mut removed = compiled();
    message(&mut removed, "Refusal").field.clear();
    assert_eq!(breaks(&release, &removed).len(), 1, "removed field");

    let mut no_kind = compiled();
    no_kind.file[0].message_type.retain(|m| m.name() != "Ping");
    assert_eq!(breaks(&release, &no_kind).len(), 1, "removed message kind");

    let mut reserving = compiled();
    message(&mut reserving, "Hello").reserved_range.push(
        prost_types::descriptor_proto::ReservedRange {
            start: Some(6),
            end: Some(7),
        },
    );
    let found = breaks(&reserving, &added);
    assert_eq!(found.len(), 1, "a reserved number reused: {found:?}");
}

/// The directory of the released version 1 of the enrollment's package, `imedge.enroll.v1`.
fn released_enrollment() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("contract/enroll-v1")
}

/// The golden frames of the enrollment, version 1, by file name: a request, the certificate it
/// receives, and a refusal.
fn golden_enroll_v1() -> Vec<(&'static str, Vec<u8>)> {
    use imedge_link::enroll::v1::{
        EnrollRefusal, EnrollRequest, EnrollResponse, Enrolled, enroll_refusal::Reason,
        enroll_response::Outcome,
    };
    let request = EnrollRequest {
        token_id: hex16("5e1d0c2b3a4f4e8d9c7b6a5f4e3d2c1b"),
        secret: (0..32).collect(),
        certificate_request: "-----BEGIN CERTIFICATE REQUEST-----\nMIIB\n-----END CERTIFICATE \
                              REQUEST-----\n"
            .into(),
        name: "edge-01".into(),
    };
    let enrolled = EnrollResponse {
        outcome: Some(Outcome::Enrolled(Enrolled {
            certificate: "-----BEGIN CERTIFICATE-----\nMIIC\n-----END CERTIFICATE-----\n".into(),
            ca_certificate: "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n".into(),
        })),
    };
    let refused = EnrollResponse {
        outcome: Some(Outcome::Refusal(EnrollRefusal {
            reason: Reason::Request.into(),
            detail: "the token names another node".into(),
        })),
    };
    vec![
        ("request.bin", request.encode_to_vec()),
        ("enrolled.bin", enrolled.encode_to_vec()),
        ("refusal.bin", refused.encode_to_vec()),
    ]
}

// The golden frames of the enrollment decode and encode back unchanged, the released schema of
// its package is kept, and a frame over 64 KiB is refused once its length arrives
// (SEC-enrollment-tokens-by-hub-command §2).
// Verifies: SEC-enrollment-tokens-by-hub-command, API-hub-link-drops-deleted-nodes
#[test]
fn the_enrollment_keeps_its_golden_frames_its_schema_and_its_frame_bound() {
    use imedge_link::enroll::v1::{EnrollRequest, EnrollResponse};
    use imedge_link::enroll::{FRAME_AT_MOST as ENROLL_AT_MOST, codec as enroll_codec};
    for (name, payload) in golden_enroll_v1() {
        let mut current = BytesMut::new();
        enroll_codec()
            .encode(bytes::Bytes::from(payload), &mut current)
            .unwrap();
        let bytes = recorded(&released_enrollment().join("frames").join(name), &current);
        let mut buffer = BytesMut::from(&bytes[..]);
        let read = enroll_codec().decode(&mut buffer).unwrap().unwrap();
        assert!(buffer.is_empty(), "{name} holds one frame");
        let again = if name == "request.bin" {
            EnrollRequest::decode(&read[..]).unwrap().encode_to_vec()
        } else {
            EnrollResponse::decode(&read[..]).unwrap().encode_to_vec()
        };
        assert_eq!(&again[..], &read[..], "{name} encodes back unchanged");
        assert_eq!(bytes, current.to_vec(), "{name} is as recorded");
    }

    let path = released_enrollment().join("descriptor_set.binpb");
    let release = FileDescriptorSet::decode(&recorded(&path, DESCRIPTOR_SET)[..]).unwrap();
    assert!(
        Schema::of(&release)
            .messages
            .contains_key(".imedge.enroll.v1.EnrollRequest")
    );
    assert_eq!(breaks(&release, &compiled()), Vec::<String>::new());

    assert_eq!(ENROLL_AT_MOST, 64 * 1024);
    let over = u32::try_from(ENROLL_AT_MOST + 1).unwrap();
    let mut buffer = BytesMut::from(&over.to_be_bytes()[..]);
    assert!(enroll_codec().decode(&mut buffer).is_err());
}
