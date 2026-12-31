//! BGP peers and VRFs read over SNMP: the agent of async-snmp, in process, serves the synthetic
//! walks of `crates/imedge-domain/tests/routing/` per community, and the node plans its targets,
//! polls them through this adapter and `SnmpPollCollector`, and maps the answers with the
//! scenarios (ARC-scenarios-neutral-in-domain).
//!
//! The ticket asks for two FRR containers with a BGP session in the default VRF and in another
//! one. The Dev Container runs no container engine, so the agents stand in for FRR: each serves a
//! walk written after the walk of FRR's documentation of its SNMP support, with the index FRR
//! writes and the VRF's id in bgp4V2PeerInstance. The maintainer accepted them as the substitute
//! (2026-11-22); a real FRR has not been read, and the ticket of real device walks reads two FRR
//! containers once the Dev Container runs a container engine. The contexts of VRFs are asked over
//! SNMPv3 context names, as the node asks them.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod common;

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use async_snmp::agent::Agent;
use async_snmp::handler::{
    BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, RequestContext, SecurityName,
};
use async_snmp::v3::AuthoritativeEngine;
use async_snmp::{ListenerSource, UsmUser, UsmUserEntry, Value, VarBind};
use common::*;
use imedge_app::ports::{PollCollector, SnmpPort};
use imedge_app::snmp::{Secret, Security, SnmpCredential};
use imedge_app::{Answer, SnmpPollCollector, TargetPlan, plan_targets};
use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{Profiles, RawValue, RawValues, Scenario, SnmpContext, SnmpRequest, Target};
use tokio::runtime::Runtime;

/// The raw values of each target of a poll, without what it answered.
fn raw_of(answers: Vec<(RawValues, Answer)>) -> Vec<RawValues> {
    answers.into_iter().map(|(raw, _)| raw).collect()
}

/// The objects each SNMPv2c community, or each SNMPv3 context name, reads, as one agent serves
/// them.
struct Walks(HashMap<Vec<u8>, BTreeMap<async_snmp::Oid, Value>>);

impl Walks {
    fn objects(&self, context: &RequestContext) -> Option<&BTreeMap<async_snmp::Oid, Value>> {
        let name = match context.security_name() {
            SecurityName::Community(community) => community.as_bytes(),
            SecurityName::Usm(_) => context.context_name().as_ref(),
        };
        self.0.get(name)
    }
}

impl MibHandler for Walks {
    fn get<'a>(
        &'a self,
        context: &'a RequestContext,
        oid: &'a async_snmp::Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            Ok(match self.objects(context).and_then(|o| o.get(oid)) {
                Some(value) => GetResult::Value(value.clone()),
                None => GetResult::NoSuchObject,
            })
        })
    }

    fn get_next<'a>(
        &'a self,
        context: &'a RequestContext,
        prefix: &'a async_snmp::Oid,
        oid: &'a async_snmp::Oid,
        before: Option<&'a async_snmp::Oid>,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        Box::pin(async move {
            let next = self.objects(context).and_then(|objects| {
                objects
                    .range((
                        std::ops::Bound::Excluded(oid.clone()),
                        std::ops::Bound::Unbounded,
                    ))
                    .find(|(next, _)| next.starts_with(prefix))
                    .filter(|(next, _)| before.is_none_or(|bound| *next < bound))
            });
            Ok(match next {
                Some((oid, value)) => {
                    GetNextResult::Value(VarBind::new(oid.clone(), value.clone()))
                }
                None => GetNextResult::EndOfMibView,
            })
        })
    }
}

/// The objects of snmprec text; a number is served as a Gauge32 where it fits one.
fn objects(text: &str) -> BTreeMap<async_snmp::Oid, Value> {
    let walk = RecordedWalk::parse(text).unwrap();
    walk.answer(&SnmpRequest::Table(vec![vec![1]]))
        .into_iter()
        .map(|(name, value)| {
            let value = match value {
                RawValue::Integer(n) => match u32::try_from(n) {
                    Ok(n) => Value::Gauge32(n),
                    Err(_) => Value::Integer(i32::try_from(n).unwrap()),
                },
                RawValue::Octets(octets) => Value::OctetString(octets.into()),
                RawValue::ObjectIdentifier(arcs) => Value::ObjectIdentifier(arcs.into()),
                RawValue::IpAddress(address) => Value::IpAddress(address),
                other => panic!("no walk of this test holds {other:?}"),
            };
            (name.parse().unwrap(), value)
        })
        .collect()
}

fn walk_file(name: &str) -> String {
    let path = format!(
        "{}/../imedge-domain/tests/routing/{name}.snmprec",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(path).unwrap()
}

/// The SNMPv3 user of the agents, without authentication or privacy.
const USER: &str = "monitor";

/// Starts an agent that serves each community, or each context name of the SNMPv3 user `USER`,
/// its objects.
fn start(runtime: &Runtime, communities: Vec<(&str, String)>) -> SocketAddr {
    let names: Vec<String> = communities.iter().map(|(c, _)| (*c).to_owned()).collect();
    let walks = Walks(
        communities
            .into_iter()
            .map(|(community, text)| (community.as_bytes().to_vec(), objects(&text)))
            .collect(),
    );
    static AGENTS: AtomicU32 = AtomicU32::new(0);
    let engine_id = format!("imedge-routing-{}", AGENTS.fetch_add(1, Ordering::Relaxed));
    let engine =
        AuthoritativeEngine::install(engine_id.into_bytes(), |_| Ok::<(), Infallible>(())).unwrap();
    // Each name is also a context of the SNMPv3 user, which the agent must declare.
    let mut builder = Agent::builder()
        .listener(ListenerSource::udp("127.0.0.1:0"))
        .authoritative_engine(engine)
        .communities(names.clone())
        .usm_user(UsmUserEntry::new(UsmUser::new(USER.as_bytes().to_vec())))
        .read_handler("1.3.6.1".parse().unwrap(), Arc::new(walks))
        .allow_all_access();
    for name in names.into_iter().filter(|n| !n.is_empty()) {
        builder = builder.command_context(name.into_bytes());
    }
    let (agent, runner, _) = runtime.block_on(builder.prepare()).unwrap().into_parts();
    let address = agent.bound_addresses()[0].local_addr;
    // The runner serves while the handle of the agent lives.
    runtime.spawn(async move {
        let _agent = agent;
        runner.run().await
    });
    address
}

fn runtime() -> Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn public() -> Arc<SnmpCredential> {
    Arc::new(SnmpCredential::V2c {
        community: Secret::new("public"),
    })
}

/// The plans of the targets, each answered.
fn plans(port: &dyn SnmpPort, targets: &[(Target, Arc<SnmpCredential>)]) -> Vec<TargetPlan> {
    plan_targets(port, Profiles::embedded(), targets)
        .into_iter()
        .map(|plan| plan.expect("the agent answers"))
        .collect()
}

/// The `bgp_peer` records of one poll of a scenario, as `routing instance/address as AS`.
fn peers(scenario: &Scenario, collector: &SnmpPollCollector, target: Target) -> Vec<String> {
    let raw = collector
        .poll_answered(&scenario.source.request, &[target])
        .map(raw_of)
        .unwrap();
    scenario
        .records(&raw[0])
        .iter()
        .filter(|r| r.kind == "bgp_peer")
        .map(|r| {
            format!(
                "{}/{} as {}",
                r.get("routing_instance").unwrap(),
                r.get("remote_address").unwrap(),
                r.get("remote_as").unwrap()
            )
        })
        .collect()
}

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn two_frr_routers_report_their_peers_with_the_vrf_of_each() {
    let runtime = runtime();
    let a = start(&runtime, vec![("public", walk_file("frr-a"))]);
    let b = start(&runtime, vec![("public", walk_file("frr-b"))]);
    let dir = scratch("routing-frr");
    let port = Arc::new(collector(&dir, |_| {}));
    let targets: Vec<(Target, Arc<SnmpCredential>)> = [a, b]
        .iter()
        .map(|address| (address.to_string().parse().unwrap(), public()))
        .collect();
    let plans = plans(port.as_ref(), &targets);
    for plan in &plans {
        assert_eq!(plan.profile, "linux-net-snmp");
        assert!(
            plan.scenarios.contains(&"bgp4v2-draft-peers".to_owned()),
            "{:?}",
            plan.scenarios
        );
    }
    let collector = SnmpPollCollector::new(
        Arc::clone(&port) as Arc<dyn SnmpPort>,
        targets.iter().cloned().collect(),
        10,
    );
    let scenario = Scenario::defined("bgp4v2-draft-peers").unwrap();
    // FRR names a VRF by its id: 0, written default, for the default VRF, the other VRF's id
    // for its peer.
    assert_eq!(
        peers(&scenario, &collector, targets[0].0),
        ["default/192.0.2.1 as 64500", "default/2001:db8::1 as 65550"]
    );
    assert_eq!(
        peers(&scenario, &collector, targets[1].0),
        ["7/198.51.100.1 as 64501"]
    );
}

/// Two FRR bgpd of the Dev Container, each attached over AgentX to a net-snmp agent and in session
/// with the other in the default VRF (`tools/walks/lab.sh`), captured and anonymised by
/// `tools/walks/walks.py` into the walks `frr-captured-a` and `frr-captured-b`: the node plans
/// both targets, polls each over SNMP, and reports each end of the session as the other's peer.
/// With `IMEDGE_FRR_AGENTS=<community>@<address>,<community>@<address>` it polls running agents,
/// such as those of the lab, instead of the captures. A VRF other than the default needs
/// `NET_ADMIN`, which the Dev Container lacks; the test of the synthetic walks above stands in
/// for it.
// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn two_frr_routers_of_the_dev_container_report_each_other_as_peers() {
    let runtime = runtime();
    let targets: Vec<(Target, Arc<SnmpCredential>)> = match std::env::var("IMEDGE_FRR_AGENTS") {
        Ok(agents) => agents
            .split(',')
            .map(|agent| {
                let (community, address) = agent.rsplit_once('@').expect("community@address");
                let credential = SnmpCredential::V2c {
                    community: Secret::new(community),
                };
                (address.parse().unwrap(), Arc::new(credential))
            })
            .collect(),
        Err(_) => ["frr-captured-a", "frr-captured-b"]
            .iter()
            .map(|walk| {
                let address = start(&runtime, vec![("public", walk_file(walk))]);
                (address.to_string().parse().unwrap(), public())
            })
            .collect(),
    };
    let dir = scratch("routing-frr-captured");
    let port = Arc::new(collector(&dir, |_| {}));
    for plan in plans(port.as_ref(), &targets) {
        assert_eq!(plan.profile, "linux-net-snmp");
        assert!(
            plan.scenarios.contains(&"bgp4v2-draft-peers".to_owned()),
            "{:?}",
            plan.scenarios
        );
    }
    let collector = SnmpPollCollector::new(
        Arc::clone(&port) as Arc<dyn SnmpPort>,
        targets.iter().cloned().collect(),
        10,
    );
    let scenario = Scenario::defined("bgp4v2-draft-peers").unwrap();
    let field = |r: &imedge_domain::InventoryRecord, name: &str| r.get(name).unwrap().to_string();
    let ends: Vec<_> = targets
        .iter()
        .map(|(target, _)| {
            let raw = collector
                .poll_answered(&scenario.source.request, &[*target])
                .map(raw_of)
                .unwrap();
            let records: Vec<_> = scenario
                .records(&raw[0])
                .into_iter()
                .filter(|r| r.kind == "bgp_peer")
                .collect();
            assert_eq!(records.len(), 1, "{target}: {records:?}");
            let r = &records[0];
            assert_eq!(field(r, "routing_instance"), "default");
            assert_eq!(field(r, "state"), "established");
            [
                field(r, "local_address"),
                field(r, "remote_address"),
                field(r, "local_as"),
                field(r, "remote_as"),
            ]
        })
        .collect();
    let [a, b] = [&ends[0], &ends[1]];
    assert_eq!(
        (&a[0], &a[1]),
        (&b[1], &b[0]),
        "the addresses of the two ends"
    );
    assert_eq!(
        (&a[2], &a[3]),
        (&b[3], &b[2]),
        "the AS numbers of the two ends"
    );
    assert_ne!(a[2], a[3], "a session between two AS");
}

/// A peer of BGP4-MIB at 198.51.100.1, as the context of a VRF serves it.
fn vrf_peer(asn: u32) -> String {
    let b = "1.3.6.1.2.1.15.3.1";
    let i = "198.51.100.1";
    format!(
        "{b}.1.{i}|64|10.0.9.1\n{b}.2.{i}|2|6\n{b}.3.{i}|2|2\n{b}.5.{i}|64|198.51.100.254\n\
         {b}.9.{i}|2|{asn}\n{b}.16.{i}|66|60\n"
    )
}

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn a_cisco_router_serves_each_vrf_in_its_context_and_the_rows_map_to_that_vrf() {
    let runtime = runtime();
    // The default context maps the contexts to their VRFs and holds the global table's peers;
    // each context, named by an SNMPv3 request, holds that VRF's peer. The node asks the contexts
    // of VRFs over SNMPv3 only.
    let default = format!(
        "{}{}",
        walk_file("cisco-context-mapping-mib"),
        walk_file("bgp4-mib")
            .lines()
            .filter(|l| !l.starts_with("1.3.6.1.2.1.1."))
            .map(|l| format!("{l}\n"))
            .collect::<String>()
    );
    let address = start(
        &runtime,
        vec![
            ("", default),
            ("vrf-red", vrf_peer(64501)),
            ("vrf-blue", vrf_peer(65551)),
        ],
    );
    let dir = scratch("routing-contexts");
    let port = Arc::new(collector(&dir, |_| {}));
    let router: Target = address.to_string().parse().unwrap();
    let v3 = SnmpCredential::v3(USER, Security::NoAuthNoPriv).unwrap();
    let targets = vec![(router, Arc::new(v3))];
    let plan = plans(port.as_ref(), &targets).remove(0);
    assert_eq!(plan.profile, "cisco-ios");
    for scenario in ["cisco-context-mapping", "bgp-peers"] {
        assert!(
            plan.scenarios.contains(&scenario.to_owned()),
            "{:?}",
            plan.scenarios
        );
    }
    let credentials: HashMap<Target, Arc<SnmpCredential>> = targets.into_iter().collect();
    let quirks = HashMap::from([(router, plan.quirks.clone())]);
    let collector = SnmpPollCollector::new(
        Arc::clone(&port) as Arc<dyn SnmpPort>,
        credentials.clone(),
        10,
    )
    .with_quirks(quirks.clone());
    let mapping = Scenario::defined("cisco-context-mapping").unwrap();
    let raw = collector
        .poll_answered(&mapping.source.request, &[router])
        .map(raw_of)
        .unwrap();
    let contexts = SnmpContext::named_by(&mapping.records(&raw[0]));
    assert_eq!(
        contexts.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["vrf-blue", "vrf-red"]
    );
    let collector = SnmpPollCollector::new(Arc::clone(&port) as Arc<dyn SnmpPort>, credentials, 10)
        .with_quirks(quirks)
        .with_contexts(HashMap::from([(router, contexts)]));
    assert_eq!(
        peers(&Scenario::defined("bgp-peers").unwrap(), &collector, router),
        [
            "default/192.0.2.1 as 64500",
            "default/192.0.2.2 as 23456",
            "BLUE/198.51.100.1 as 65551",
            "RED/198.51.100.1 as 64501",
        ]
    );
}
