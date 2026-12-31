//! The agent of async-snmp, in process, with every user of the cases.

use std::collections::{BTreeMap, HashSet};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use async_snmp::agent::Agent;
use async_snmp::handler::{
    BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, RequestContext, SetHandler,
    SetRequest, SetResult, SetValidationError,
};
use async_snmp::v3::{AuthoritativeEngine, DesSaltState};
use async_snmp::{ListenerSource, PduType, UsmUser, UsmUserEntry, Value, VarBind};
use imedge_app::snmp::{AuthProtocol, PrivProtocol, Security, SnmpCredential};
use tokio::runtime::Runtime;

use super::{COMMUNITY, Case, DESCRIPTION, SYS_DESCR};

/// The PDU types of the requests a recording agent handed to its handler.
pub type Requests = Arc<Mutex<HashSet<PduType>>>;

/// The system group, read only. A recording one is registered for every object identifier under
/// `1.3` and as the writer of every set, so that each request with a binding reaches it, and notes
/// the PDU type of each.
struct System {
    table: BTreeMap<async_snmp::Oid, Value>,
    requests: Option<Requests>,
}

impl System {
    fn note(&self, ctx: &RequestContext) {
        if let Some(requests) = &self.requests {
            requests.lock().unwrap().insert(ctx.pdu_type());
        }
    }
}

impl MibHandler for System {
    fn get<'a>(
        &'a self,
        ctx: &'a RequestContext,
        oid: &'a async_snmp::Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        self.note(ctx);
        Box::pin(async move {
            Ok(match self.table.get(oid) {
                Some(value) => GetResult::Value(value.clone()),
                None => GetResult::NoSuchObject,
            })
        })
    }

    fn get_next<'a>(
        &'a self,
        ctx: &'a RequestContext,
        prefix: &'a async_snmp::Oid,
        oid: &'a async_snmp::Oid,
        before: Option<&'a async_snmp::Oid>,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        self.note(ctx);
        Box::pin(async move {
            let next = self
                .table
                .range((
                    std::ops::Bound::Excluded(oid.clone()),
                    std::ops::Bound::Unbounded,
                ))
                .find(|(next, _)| next.starts_with(prefix))
                .filter(|(next, _)| before.is_none_or(|bound| *next < bound));
            Ok(match next {
                Some((oid, value)) => {
                    GetNextResult::Value(VarBind::new(oid.clone(), value.clone()))
                }
                None => GetNextResult::EndOfMibView,
            })
        })
    }
}

/// The writer of a recording agent: it notes the set and writes nothing.
impl SetHandler for System {
    fn set<'a>(&'a self, request: SetRequest<'a>) -> BoxFuture<'a, SetResult> {
        self.note(request.context());
        Box::pin(async move {
            let first = request.bindings().next().expect("a set has a binding");
            Err(first.reject(SetValidationError::NotWritable))
        })
    }
}

/// The protocols as G-2 names them: AES-192C and AES-256C are the Cisco (Reeder) extension.
fn auth(protocol: AuthProtocol) -> async_snmp::AuthProtocol {
    match protocol {
        AuthProtocol::Md5 => async_snmp::AuthProtocol::Md5,
        AuthProtocol::Sha1 => async_snmp::AuthProtocol::Sha1,
        AuthProtocol::Sha224 => async_snmp::AuthProtocol::Sha224,
        AuthProtocol::Sha256 => async_snmp::AuthProtocol::Sha256,
        AuthProtocol::Sha384 => async_snmp::AuthProtocol::Sha384,
        AuthProtocol::Sha512 => async_snmp::AuthProtocol::Sha512,
    }
}

fn privacy(protocol: PrivProtocol) -> async_snmp::PrivProtocol {
    match protocol {
        PrivProtocol::Des => async_snmp::PrivProtocol::Des,
        PrivProtocol::TripleDes => async_snmp::PrivProtocol::Des3,
        PrivProtocol::Aes128 => async_snmp::PrivProtocol::Aes128,
        PrivProtocol::Aes192 => async_snmp::PrivProtocol::Aes192Blumenthal,
        PrivProtocol::Aes256 => async_snmp::PrivProtocol::Aes256Blumenthal,
        PrivProtocol::Aes192C => async_snmp::PrivProtocol::Aes192Reeder,
        PrivProtocol::Aes256C => async_snmp::PrivProtocol::Aes256Reeder,
    }
}

/// Starts the agent with every user of `cases` on its own runtime.
pub fn start_agent(runtime: &Runtime, cases: &[Case]) -> SocketAddr {
    start_agent_as(runtime, cases, "127.0.0.1:0", b"imedge-test-agent").0
}

/// Starts the agent with every user of `cases`, recording the PDU type of each request that
/// reaches its handler: without the built-in objects of async-snmp, the handler reads every
/// object identifier under `1.3` and writes every set, so a set of any object reaches it.
pub fn start_recording_agent(runtime: &Runtime, cases: &[Case]) -> (SocketAddr, Requests) {
    let requests = Requests::default();
    let (address, _) = build(
        runtime,
        cases,
        "127.0.0.1:0",
        b"imedge-test-agent",
        Some(Arc::clone(&requests)),
    );
    (address, requests)
}

/// Starts the agent on `bind` with the engine ID; the function it returns stops the agent.
pub fn start_agent_as(
    runtime: &Runtime,
    cases: &[Case],
    bind: &str,
    engine_id: &[u8],
) -> (SocketAddr, impl FnOnce() + use<>) {
    build(runtime, cases, bind, engine_id, None)
}

fn build(
    runtime: &Runtime,
    cases: &[Case],
    bind: &str,
    engine_id: &[u8],
    requests: Option<Requests>,
) -> (SocketAddr, impl FnOnce() + use<>) {
    let mut table = BTreeMap::new();
    table.insert(
        SYS_DESCR.parse().unwrap(),
        Value::OctetString(DESCRIPTION.into()),
    );
    let engine =
        AuthoritativeEngine::install(engine_id.to_vec(), |_| Ok::<(), Infallible>(())).unwrap();
    let des = DesSaltState::install(|_| Ok::<(), Infallible>(())).unwrap();
    let recording = requests.is_some();
    let system = Arc::new(System { table, requests });
    let mut builder = Agent::builder()
        .listener(ListenerSource::udp(bind))
        .community(COMMUNITY)
        .authoritative_engine(engine)
        .des_salt_state(des)
        .allow_all_access();
    builder = if recording {
        builder
            .without_builtin_handlers()
            .read_handler("1.3".parse().unwrap(), Arc::clone(&system) as _)
            .set_handler(system)
    } else {
        builder.read_handler("1.3.6.1.2.1.1".parse().unwrap(), system)
    };
    for case in cases {
        let SnmpCredential::V3 { user, security, .. } = case.credential.as_ref() else {
            continue;
        };
        let usm = UsmUser::new(user.clone().into_bytes());
        let entry = match security {
            Security::NoAuthNoPriv => UsmUserEntry::new(usm),
            Security::AuthNoPriv {
                auth: a,
                auth_password,
            } => localized(usm.auth(auth(*a), auth_password.expose()), engine_id),
            Security::AuthPriv {
                auth: a,
                auth_password,
                privacy: p,
                priv_password,
            } => localized(
                usm.auth_priv(
                    auth(*a),
                    auth_password.expose(),
                    privacy(*p),
                    priv_password.expose(),
                ),
                engine_id,
            ),
        };
        builder = builder.usm_user(entry);
    }
    let (agent, runner, _) = runtime.block_on(builder.prepare()).unwrap().into_parts();
    let address = agent.bound_addresses()[0].local_addr;
    let token = agent.cancellation_token();
    // The runner serves while the handle of the agent lives.
    runtime.spawn(async move {
        let _agent = agent;
        runner.run().await
    });
    (address, move || token.cancel())
}

/// The entry of an authenticated user, its keys localized to the agent's engine.
fn localized(user: async_snmp::v3::CryptoResult<UsmUser>, engine_id: &[u8]) -> UsmUserEntry {
    let user = user.unwrap().localize(engine_id.to_vec()).unwrap();
    UsmUserEntry::for_engine(engine_id.to_vec(), user).unwrap()
}
