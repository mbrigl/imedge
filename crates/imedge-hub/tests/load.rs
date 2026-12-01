//! The change sources of the benchmark against the hub's program (ticket 05 of the hub): a node
//! with a backlog, whose every change the hub stores, and several nodes under a steady load, whose
//! stored positions follow their newest changes. The figures themselves come from a run of the
//! benchmark, `bench/baseline.py --node hub`; this test holds that the sources speak the hub link
//! as the hub reads it.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{HUB, Hub, peer};
use imedge_adapter_pki::testing::Holder;
use imedge_app::peer::Role;
use imedge_app::ports::InventoryRepository;
use imedge_domain::{FieldValue, StreamPosition};
use imedge_hub_load::{LoadPlan, TARGETS, backlog, load, read_pki};
use uuid::Uuid;

/// The DNS name of the hub's certificate, under which the sources check it.
const NAME: &str = "imedge-hub";

/// Writes the CA of `hub` and a certificate of it for each of `nodes` where the sources read
/// them, and gives the hub a certificate with its UUID and the name the sources check.
fn pki(hub: &Hub, nodes: &[Uuid]) -> std::path::PathBuf {
    let own = hub.ca.issue(&Holder {
        dns: Some(NAME.into()),
        ..Holder::node(HUB, &[Role::Peer])
    });
    std::fs::write(hub.dir.join("node.pem"), &own.certificate).unwrap();
    std::fs::write(hub.dir.join("node.key"), &own.key).unwrap();
    let pki = hub.dir.join("pki");
    std::fs::create_dir_all(pki.join("nodes")).unwrap();
    std::fs::write(pki.join("ca.pem"), hub.ca.certificate()).unwrap();
    for node in nodes {
        let issued = peer(&hub.ca, *node);
        let file = |ext: &str| pki.join("nodes").join(format!("{node}.{ext}"));
        std::fs::write(file("pem"), &issued.certificate).unwrap();
        std::fs::write(file("key"), &issued.key).unwrap();
    }
    pki
}

fn sources(
    pki: &Path,
    first: usize,
    count: usize,
) -> (imedge_hub_load::Hub, Vec<imedge_hub_load::Node>) {
    let (roots, nodes) = read_pki(pki, first, count).unwrap();
    let hub = imedge_hub_load::Hub {
        address: String::new(),
        name: NAME.into(),
        roots: Arc::new(roots),
    };
    (hub, nodes)
}

// Verifies: Q-1, Q-6, API-hub-node-protocol
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sources_of_the_benchmark_are_stored_by_the_hub() {
    let hub = Hub::new("load");
    let mut uuids: Vec<Uuid> = (1..=13).map(|n| Uuid::from_u128(0xb0_0000 + n)).collect();
    uuids.sort();
    let pki = pki(&hub, &uuids);
    let running = hub.start();

    let (mut link, mut nodes) = sources(&pki, 0, 1);
    link.address.clone_from(&hub.address);
    let changes = 3 * TARGETS;
    let run = backlog(&link, nodes.remove(0), changes, Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(
        run.newest,
        StreamPosition {
            ms: run.newest.ms,
            seq: changes
        }
    );
    assert_eq!(run.stored, run.newest);
    assert!(run.seconds > 0.0);

    // More nodes than the hub admits handshakes of one address at once: each source links from
    // an address of its own, as edge nodes do from their hosts.
    let (mut link, nodes) = sources(&pki, 1, 12);
    link.address.clone_from(&hub.address);
    let plan = LoadPlan {
        rate: 600.0,
        duration: Duration::from_secs(2),
        drained_below_s: 2.0,
        drain_at_most: Duration::from_secs(30),
    };
    let loaded = load(&link, nodes, plan).await.unwrap();
    assert!(loaded.pushed >= 1_190, "{loaded:?}");
    assert!(loaded.drain_s.is_some(), "{loaded:?}");
    assert_eq!(loaded.positions.len(), 12);
    for (_, stored, newest) in &loaded.positions {
        assert_eq!(stored, newest, "{loaded:?}");
    }

    let (log, _) = hub.stop(running);
    let first = uuids[0];
    let (records, state) = hub.inventory(move |inventory| {
        (
            inventory.inventory_records(first).unwrap(),
            inventory.stream_state(first).unwrap().unwrap(),
        )
    });
    assert_eq!(state.position, run.newest, "{log}");
    assert_eq!(state.error, None);
    // Three rounds over the targets: created reachable, updated failing, then reachable again.
    assert_eq!(records.len(), usize::try_from(TARGETS).unwrap(), "{log}");
    for record in &records {
        assert_eq!(record.record.kind, "target_health");
        assert_eq!(
            record.record.fields,
            [("state".to_owned(), FieldValue::Text("reachable".into()))]
        );
    }
}
