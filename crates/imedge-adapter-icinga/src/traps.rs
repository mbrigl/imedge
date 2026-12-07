//! The traps of the hub's edge nodes as events of Icinga 2 (decision 37 of the maintainer,
//! 2026-12-04): each trap becomes the result of the passive service
//! [`SERVICE`](imedge_app::trap_forwarding::SERVICE) of the host that matches the trap's target,
//! through the action `process-check-result` of the Icinga API. The host matches as for the
//! performance data: its name is the target's UUID, in the hyphenated form of lower case. The
//! result has the state WARNING, and the trap's text as its output, whose last line names the node
//! UUID and the trap's position in the node's trap stream ([`imedge_app::trap_forwarding::text`]);
//! its check source is the node UUID.
//!
//! What the API answers decides what becomes of the trap ([`TrapDelivery`]):
//!
//! - a success whose results each carry the code 200 takes it;
//! - 404, the host or its service does not exist, and any other answer of 400 to 499 but 401, 403,
//!   408, and 429 refuse it for good, and so does a result whose code says the object refused it,
//!   such as for passive checks that are off: sent again, it would be refused again;
//! - no answer, 401 and 403, which the API user's settings decide, 408, 429, and any answer of 500
//!   to 599 whose results do not all refuse it, fail: the hub tries the same trap again later.
//!
//! The hub creates nothing in the configuration of Icinga 2: the operator defines the passive
//! service, such as by an apply rule.

use std::sync::Arc;
use std::time::Duration;

use imedge_app::ports::{TrapDelivery, TrapEvents};
use imedge_app::trap_forwarding::{SERVICE, text};
use imedge_domain::KeptTrap;
use serde_json::Value as Json;
use uuid::Uuid;

use crate::api::{ApiSettings, IcingaApi};

/// The exit status of a service result in the state WARNING.
pub const WARNING: u8 = 1;

/// How long the hub waits for the API to answer the event of one trap.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// The longest part of an answer of the API that a reason quotes, in bytes.
const QUOTED_AT_MOST: usize = 512;

impl IcingaApi {
    /// Sends the result of the service `service` of the host `host` with the exit status
    /// `exit_status`, the output `output`, and the check source `source`, through the action
    /// `process-check-result`, and says what became of it.
    pub async fn process_check_result(
        &self,
        (host, service): (&str, &str),
        exit_status: u8,
        output: &str,
        source: &str,
    ) -> TrapDelivery {
        let url = match self.base().join("v1/actions/process-check-result") {
            Ok(url) => url,
            Err(e) => return TrapDelivery::Failed(e.to_string()),
        };
        let body = serde_json::json!({
            "type": "Service",
            "service": format!("{host}!{service}"),
            "exit_status": exit_status,
            "plugin_output": output,
            "check_source": source,
        });
        let request = self
            .authorised(self.client().post(url))
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .body(body.to_string());
        let response = match tokio::time::timeout(ANSWER_WITHIN, request.send()).await {
            Err(_) => {
                return TrapDelivery::Failed(format!(
                    "no answer within {} seconds",
                    ANSWER_WITHIN.as_secs()
                ));
            }
            Ok(Err(e)) => return TrapDelivery::Failed(e.to_string()),
            Ok(Ok(response)) => response,
        };
        let status = response.status().as_u16();
        let answer = match tokio::time::timeout(ANSWER_WITHIN, response.bytes()).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(e)) => return TrapDelivery::Failed(e.to_string()),
            Err(_) => {
                return TrapDelivery::Failed(format!(
                    "no whole answer within {} seconds",
                    ANSWER_WITHIN.as_secs()
                ));
            }
        };
        judged(status, &answer)
    }
}

/// What the answer `answer` of the status `status` to a result makes of the trap.
pub fn judged(status: u16, answer: &[u8]) -> TrapDelivery {
    let codes: Option<Vec<u64>> = serde_json::from_slice::<Json>(answer).ok().and_then(|a| {
        a.get("results")?
            .as_array()?
            .iter()
            .map(|r| r.get("code").and_then(Json::as_f64).map(|c| c as u64))
            .collect()
    });
    let quoted = quote(answer);
    let refused_by_object = codes
        .as_deref()
        .is_some_and(|c| !c.is_empty() && c.iter().all(|c| (400..500).contains(c)));
    match status {
        200..=299 => match codes.as_deref() {
            Some(codes) if !codes.is_empty() && codes.iter().all(|c| *c == 200) => {
                TrapDelivery::Taken
            }
            _ if refused_by_object => TrapDelivery::Refused(format!("{status}: {quoted}")),
            _ => TrapDelivery::Failed(format!("{status}: {quoted}")),
        },
        401 | 403 | 408 | 429 => TrapDelivery::Failed(format!("{status}: {quoted}")),
        400..=499 => TrapDelivery::Refused(format!("{status}: {quoted}")),
        _ if refused_by_object => TrapDelivery::Refused(format!("{status}: {quoted}")),
        _ => TrapDelivery::Failed(format!("{status}: {quoted}")),
    }
}

/// At most [`QUOTED_AT_MOST`] bytes of `answer`, cut at a character boundary, as text.
fn quote(answer: &[u8]) -> String {
    let text = String::from_utf8_lossy(answer);
    let mut end = text.len().min(QUOTED_AT_MOST);
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text[..end].trim().to_owned()
}

/// The events of traps to the Icinga API, sent from the blocking port of the application crate on
/// a runtime of their own, with a client of their own.
///
/// The sender may be dropped on any thread, a worker of another runtime included, as where the
/// hub link's runtime drops its tasks at the hub's stop: its drop shuts its runtime down without
/// waiting, which a drop of the runtime itself would refuse there with a panic.
pub struct IcingaTraps {
    api: Arc<IcingaApi>,
    /// None once dropped.
    runtime: Option<tokio::runtime::Runtime>,
}

impl Drop for IcingaTraps {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

impl IcingaTraps {
    /// The sender to the API that `settings` names.
    ///
    /// # Errors
    /// When the client or its runtime cannot be built.
    pub fn new(settings: &ApiSettings) -> Result<Self, String> {
        let api = Arc::new(IcingaApi::new(settings)?);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        Ok(IcingaTraps {
            api,
            runtime: Some(runtime),
        })
    }
}

impl TrapEvents for IcingaTraps {
    fn send(&self, node: Uuid, trap: &KeptTrap) -> TrapDelivery {
        let host = trap.target.hyphenated().to_string();
        let output = text(node, trap);
        let source = node.hyphenated().to_string();
        let Some(runtime) = &self.runtime else {
            return TrapDelivery::Failed("the sender of trap events was dropped".into());
        };
        runtime.block_on(
            self.api
                .process_check_result((&host, SERVICE), WARNING, &output, &source),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The review of ticket 13 of the hub: the last holder of the sender may drop it on a worker of
    // the hub link's runtime at the hub's stop, inside an asynchronous context, where a runtime
    // that is dropped as it is panics.
    // Verifies: API-hub-link-drops-deleted-nodes
    #[tokio::test]
    async fn the_sender_is_dropped_inside_a_runtime_without_a_panic() {
        let ca = imedge_adapter_pki::testing::TestCa::new("Icinga CA");
        let traps = IcingaTraps::new(&ApiSettings {
            url: "https://localhost:5665".into(),
            user: "imedge".into(),
            password: "secret of the test".into(),
            ca: ca.certificate().as_bytes().to_vec(),
        })
        .unwrap();
        drop(traps);
    }

    // Decision 37 of the maintainer: what the API answers decides whether the hub tries a trap
    // again or passes it; a missing service refuses it for good.
    #[test]
    fn the_answer_of_the_api_decides_whether_a_trap_is_taken_refused_or_tried_again() {
        let taken = br#"{"results":[{"code":200.0,"status":"Successfully processed check result for object 'h!SNMP Traps'."}]}"#;
        assert_eq!(judged(200, taken), TrapDelivery::Taken);
        let missing = br#"{"error":404.0,"status":"No objects found."}"#;
        assert!(
            matches!(judged(404, missing), TrapDelivery::Refused(r) if r.contains("No objects"))
        );
        let passive_off =
            br#"{"results":[{"code":403.0,"status":"Passive checks are disabled for object 'h!SNMP Traps'."}]}"#;
        assert!(matches!(judged(500, passive_off), TrapDelivery::Refused(_)));
        assert!(matches!(judged(200, passive_off), TrapDelivery::Refused(_)));
        assert!(matches!(judged(400, b"bad"), TrapDelivery::Refused(_)));
        for status in [401, 403, 408, 429, 500, 502, 503] {
            assert!(
                matches!(judged(status, b"<html>"), TrapDelivery::Failed(_)),
                "{status}"
            );
        }
        let failed = br#"{"results":[{"code":500.0,"status":"Error"}]}"#;
        assert!(matches!(judged(500, failed), TrapDelivery::Failed(_)));
        assert!(matches!(judged(200, b"{}"), TrapDelivery::Failed(_)));
        let long = "é".repeat(QUOTED_AT_MOST);
        let TrapDelivery::Refused(reason) = judged(400, long.as_bytes()) else {
            panic!("refused");
        };
        assert!(reason.len() <= QUOTED_AT_MOST + 5, "{}", reason.len());
    }
}
