//! The agent of async-snmp, in process, with every user of the cases.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;

use async_snmp::agent::Agent;
use async_snmp::handler::{
    BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, RequestContext,
};
use async_snmp::v3::{AuthoritativeEngine, DesSaltState};
use async_snmp::{Value, VarBind};
use imedge_app::snmp::{AuthProtocol, PrivProtocol, Security, SnmpCredential};
use tokio::runtime::Runtime;

use super::{COMMUNITY, Case, DESCRIPTION, SYS_DESCR};

/// The system group, read only.
struct System(BTreeMap<async_snmp::Oid, Value>);

impl MibHandler for System {
    fn get<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a async_snmp::Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            Ok(match self.0.get(oid) {
                Some(value) => GetResult::Value(value.clone()),
                None => GetResult::NoSuchObject,
            })
        })
    }

    fn get_next<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a async_snmp::Oid,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        Box::pin(async move {
            let next = self
                .0
                .range((
                    std::ops::Bound::Excluded(oid.clone()),
                    std::ops::Bound::Unbounded,
                ))
                .next();
            Ok(match next {
                Some((oid, value)) => {
                    GetNextResult::Value(VarBind::new(oid.clone(), value.clone()))
                }
                None => GetNextResult::EndOfMibView,
            })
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

/// Starts the agent on `bind` with the engine ID; the function it returns stops the agent.
pub fn start_agent_as(
    runtime: &Runtime,
    cases: &[Case],
    bind: &str,
    engine_id: &[u8],
) -> (SocketAddr, impl FnOnce() + use<>) {
    let mut table = BTreeMap::new();
    table.insert(
        SYS_DESCR.parse().unwrap(),
        Value::OctetString(DESCRIPTION.into()),
    );
    let engine =
        AuthoritativeEngine::install(engine_id.to_vec(), |_| Ok::<(), Infallible>(())).unwrap();
    let des = DesSaltState::install(|_| Ok::<(), Infallible>(())).unwrap();
    let mut builder = Agent::builder()
        .bind(bind)
        .community(COMMUNITY)
        .authoritative_engine(engine)
        .des_salt_state(des)
        .handler("1.3.6.1.2.1.1".parse().unwrap(), Arc::new(System(table)))
        .allow_all_access();
    for case in cases {
        let SnmpCredential::V3 { user, security, .. } = case.credential.as_ref() else {
            continue;
        };
        builder = builder
            .usm_user(user.clone().into_bytes(), |u| match security {
                Security::NoAuthNoPriv => Ok(u),
                Security::AuthNoPriv {
                    auth: a,
                    auth_password,
                } => u.auth(auth(*a), auth_password.expose()),
                Security::AuthPriv {
                    auth: a,
                    auth_password,
                    privacy: p,
                    priv_password,
                } => u.auth_priv(
                    auth(*a),
                    auth_password.expose(),
                    privacy(*p),
                    priv_password.expose(),
                ),
            })
            .unwrap();
    }
    let agent = runtime.block_on(builder.build()).unwrap();
    let address = agent.local_addr();
    let token = agent.cancellation_token();
    runtime.spawn(async move { agent.run().await });
    (address, move || token.cancel())
}
