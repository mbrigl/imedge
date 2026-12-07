//! The enrollment on the hub link's port (SEC-enrollment-tokens-by-hub-command §1, §2, §7, §8): a
//! connection whose client hello names `imedge-enroll/1` runs a TLS handshake that requests no
//! client certificate, carries one request of the package `imedge.enroll.v1`, receives one
//! response, and ends.
//!
//! The bounds: at most [`ENROLLMENTS_AT_MOST`] such connections at once, and
//! [`ENROLLMENTS_PER_SOURCE_AT_MOST`] of one source, an address or an IPv6 /64, the next dropped
//! at once; each ended [`ENROLLMENT_LIFETIME`] after its accept; and after [`REFUSALS_AT_MOST`]
//! refusals of one source within [`REFUSAL_WINDOW`], that source is refused for the rest of the
//! window before its request is read. A refusal is a refused token or request, and also a
//! connection that fails its handshake, closes, or stalls before it sends its request, so that a
//! source cannot hold the slots without counting. An enrollment runs on bounds of its own, so it
//! never holds a permit of the handshakes of the hub links.
//!
//! The hub logs each enrollment with the token's identifier, the node UUID once the token held,
//! the source address, and the outcome; never the token's secret. The connections it drops for
//! its bounds, and those of a refused source, it logs at most once per [`DROPS_LOGGED_EVERY`],
//! with how many it dropped since.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use futures_util::{SinkExt as _, StreamExt as _};
use imedge_app::enrollment::{Enrolled, Enrollment, EnrollmentRequest, Refusal};
use imedge_link::enroll::v1::{
    EnrollRefusal, EnrollRequest, EnrollResponse, Enrolled as EnrolledMessage,
    enroll_refusal::Reason, enroll_response::Outcome,
};
use imedge_link::enroll::{ALPN, SECRET_BYTES, codec};
use prost::Message as _;
use rustls::ServerConfig;
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio::time::{Instant, timeout_at};
use tokio_rustls::StartHandshake;
use tokio_util::codec::Framed;
use uuid::Uuid;

/// How many enrollment connections the hub holds at once (§7).
pub const ENROLLMENTS_AT_MOST: usize = 16;

/// How many enrollment connections the hub holds at once of one source, so that no source holds
/// all [`ENROLLMENTS_AT_MOST`].
pub const ENROLLMENTS_PER_SOURCE_AT_MOST: usize = 2;

/// How often at most the hub logs the enrollment connections it drops.
pub const DROPS_LOGGED_EVERY: Duration = Duration::from_secs(60);

/// How long after its accept the hub ends an enrollment connection (§7).
pub const ENROLLMENT_LIFETIME: Duration = Duration::from_secs(10);

/// How many refused requests of one source the hub answers within [`REFUSAL_WINDOW`] before it
/// refuses the source for the rest of the window (§7).
pub const REFUSALS_AT_MOST: u32 = 10;

/// The window of [`REFUSALS_AT_MOST`]: one minute from the first refusal of the source.
pub const REFUSAL_WINDOW: Duration = Duration::from_secs(60);

/// What the hub needs to serve enrollments.
#[derive(Clone)]
pub struct EnrollmentSettings {
    /// The TLS of the enrollment: TLS 1.3, no client certificate, the hub's certificate followed
    /// by the CA certificate. The adapter adds the ALPN protocol.
    pub server: Arc<ServerConfig>,
    /// The use case.
    pub enrollment: Arc<Enrollment>,
}

/// The enrollments the listener serves, with their bounds.
pub(crate) struct Enrollments {
    server: Arc<ServerConfig>,
    enrollment: Arc<Enrollment>,
    slots: Arc<Semaphore>,
    refusals: Mutex<Refusals>,
    running: Mutex<HashMap<IpAddr, usize>>,
    /// The connections dropped for the bounds of the slots.
    dropped: Mutex<Drops>,
    /// The connections of a source refused unread.
    limited: Mutex<Drops>,
}

/// The connections dropped since the last line that logged them, and when that line was.
#[derive(Default)]
struct Drops {
    logged: Option<Instant>,
    since: u64,
}

impl Drops {
    /// Counts a drop at `now`; the number to log, this one among them, where a line is due.
    fn dropped(&mut self, now: Instant) -> Option<u64> {
        self.since = self.since.saturating_add(1);
        if self
            .logged
            .is_some_and(|logged| now.duration_since(logged) < DROPS_LOGGED_EVERY)
        {
            return None;
        }
        self.logged = Some(now);
        Some(std::mem::take(&mut self.since))
    }
}

/// An enrollment connection held: a slot of [`ENROLLMENTS_AT_MOST`], and one of its source's
/// [`ENROLLMENTS_PER_SOURCE_AT_MOST`] until it is dropped.
struct Held {
    enrollments: Arc<Enrollments>,
    source: IpAddr,
    _slot: tokio::sync::OwnedSemaphorePermit,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut running = self
            .enrollments
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = running.get_mut(&self.source) {
            *count -= 1;
            if *count == 0 {
                running.remove(&self.source);
            }
        }
    }
}

/// The refused requests of each source within its window: when the window started, and how
/// many. A source whose window passed counts anew, and its entry goes at the next refusal of any
/// source, so the map holds the sources refused within the last window alone.
#[derive(Default)]
struct Refusals(HashMap<IpAddr, (Instant, u32)>);

impl Refusals {
    /// Whether `source` is refused at `now`, for [`REFUSALS_AT_MOST`] refusals within its window.
    fn limited(&self, source: IpAddr, now: Instant) -> bool {
        self.0.get(&source).is_some_and(|(since, count)| {
            now.duration_since(*since) < REFUSAL_WINDOW && *count >= REFUSALS_AT_MOST
        })
    }

    /// Counts a refused request of `source` at `now`.
    fn refused(&mut self, source: IpAddr, now: Instant) {
        self.0
            .retain(|_, (since, _)| now.duration_since(*since) < REFUSAL_WINDOW);
        let (since, count) = self.0.entry(source).or_insert((now, 0));
        if now.duration_since(*since) >= REFUSAL_WINDOW {
            *since = now;
            *count = 0;
        }
        *count = count.saturating_add(1);
    }
}

/// The outcome of one connection, for the hub's log.
struct Logged {
    token: Option<Uuid>,
    node: Option<Uuid>,
    outcome: String,
    /// Whether the source was refused unread, which the hub logs as a drop.
    limited: bool,
}

impl Enrollments {
    pub(crate) fn new(settings: EnrollmentSettings) -> Self {
        let mut server = (*settings.server).clone();
        server.alpn_protocols = vec![ALPN.to_vec()];
        Enrollments {
            server: Arc::new(server),
            enrollment: settings.enrollment,
            slots: Arc::new(Semaphore::new(ENROLLMENTS_AT_MOST)),
            refusals: Mutex::default(),
            running: Mutex::default(),
            dropped: Mutex::default(),
            limited: Mutex::default(),
        }
    }

    /// Holds a slot for a connection of `source`; none where [`ENROLLMENTS_AT_MOST`] run, or
    /// [`ENROLLMENTS_PER_SOURCE_AT_MOST`] of the source, with the reason.
    fn hold(self: &Arc<Self>, source: IpAddr) -> Result<Held, String> {
        let slot = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| format!("{ENROLLMENTS_AT_MOST} enrollments run"))?;
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let count = running.entry(source).or_insert(0);
        if *count >= ENROLLMENTS_PER_SOURCE_AT_MOST {
            return Err(format!(
                "{ENROLLMENTS_PER_SOURCE_AT_MOST} enrollments of its address or IPv6 /64 run"
            ));
        }
        *count += 1;
        Ok(Held {
            enrollments: self.clone(),
            source,
            _slot: slot,
        })
    }

    /// Logs the connection from `address` dropped for `why`, of the kind `drops` counts, at most
    /// once per [`DROPS_LOGGED_EVERY`] of each kind.
    fn dropped(&self, drops: &Mutex<Drops>, address: SocketAddr, why: &str) {
        let due = drops
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .dropped(Instant::now());
        if let Some(count) = due {
            eprintln!(
                "<4>imedge-hub: dropped the enrollment from {address}: {why}; {count} dropped \
                 since the last such line, logged once per {} seconds at most",
                DROPS_LOGGED_EVERY.as_secs()
            );
        }
    }

    /// Serves the enrollment connection `start` from `address` of the source `source`, which the
    /// listener accepted at `accepted` and whose client hello named `imedge-enroll/1`, and logs
    /// it.
    pub(crate) async fn serve(
        self: Arc<Self>,
        start: StartHandshake<TcpStream>,
        (address, source): (SocketAddr, IpAddr),
        accepted: Instant,
    ) {
        let _held = match self.hold(source) {
            Ok(held) => held,
            Err(why) => {
                self.dropped(&self.dropped, address, &why);
                return;
            }
        };
        let deadline = accepted + ENROLLMENT_LIFETIME;
        let logged = match timeout_at(deadline, self.answer(start, source)).await {
            Ok(logged) => logged,
            Err(_) => {
                self.lock().refused(source, Instant::now());
                Logged {
                    token: None,
                    node: None,
                    outcome: format!(
                        "ended {} seconds after its accept",
                        ENROLLMENT_LIFETIME.as_secs()
                    ),
                    limited: false,
                }
            }
        };
        if logged.limited {
            self.dropped(&self.limited, address, &logged.outcome);
            return;
        }
        let named = |uuid: Option<Uuid>| uuid.map_or_else(|| "-".to_owned(), |u| u.to_string());
        eprintln!(
            "<6>imedge-hub: the enrollment from {address} with the token {} for the node {}: {}",
            named(logged.token),
            named(logged.node),
            logged.outcome
        );
    }

    /// Runs the handshake, reads the request, and answers it. A handshake that fails and a
    /// connection that closes before its request count as refusals of `source`.
    async fn answer(&self, start: StartHandshake<TcpStream>, source: IpAddr) -> Logged {
        let mut logged = Logged {
            token: None,
            node: None,
            outcome: String::new(),
            limited: self.lock().limited(source, Instant::now()),
        };
        let refused = |logged: &mut Logged, outcome: String| {
            self.lock().refused(source, Instant::now());
            logged.outcome = outcome;
        };
        let stream = match start.into_stream(self.server.clone()).await {
            Ok(stream) => stream,
            Err(e) => {
                refused(
                    &mut logged,
                    format!("refused: the TLS handshake failed: {e}"),
                );
                return logged;
            }
        };
        let mut framed = Framed::new(stream, codec());
        let payload = match framed.next().await {
            Some(Ok(payload)) => payload,
            Some(Err(e)) => {
                refused(&mut logged, format!("refused: no request: {e}"));
                return logged;
            }
            None => {
                refused(
                    &mut logged,
                    "refused: the node closed the connection".into(),
                );
                return logged;
            }
        };
        let limited = logged.limited;
        let (response, outcome) = if limited {
            (
                refusal(
                    Reason::Limited,
                    "too many refused requests from this address",
                ),
                format!(
                    "refused unread: {REFUSALS_AT_MOST} requests from this address were refused \
                     within {} seconds",
                    REFUSAL_WINDOW.as_secs()
                ),
            )
        } else {
            self.decide(&payload, &mut logged).await
        };
        if counts_against(&response) {
            self.lock().refused(source, Instant::now());
        }
        logged.outcome = outcome;
        let _ = framed
            .send(tokio_util::bytes::Bytes::from(response.encode_to_vec()))
            .await;
        let _ = framed.get_mut().shutdown().await;
        logged
    }

    /// The response to the request `payload` and the outcome for the log.
    async fn decide(&self, payload: &[u8], logged: &mut Logged) -> (EnrollResponse, String) {
        let request = match EnrollRequest::decode(payload) {
            Ok(request) if request.token_id.len() == 16 && request.secret.len() == SECRET_BYTES => {
                request
            }
            _ => {
                return (
                    refusal(Reason::Request, "the frame is no enrollment request"),
                    "refused: the frame is no enrollment request".into(),
                );
            }
        };
        let token = Uuid::from_slice(&request.token_id).ok();
        logged.token = token;
        let enrollment = self.enrollment.clone();
        let decided = tokio::task::spawn_blocking(move || {
            let (node, enrolled) = enrollment.enroll_noting(
                &EnrollmentRequest {
                    token: token.unwrap_or_default(),
                    secret: &request.secret,
                    certificate_request: &request.certificate_request,
                    name: &request.name,
                },
                SystemTime::now(),
            );
            (node, enrolled, enrollment.ca_certificate())
        })
        .await;
        let Ok((node, enrolled, ca)) = decided else {
            return (
                refusal(Reason::Failed, "the hub failed"),
                "failed: the enrollment did not end".into(),
            );
        };
        logged.node = node;
        answer_of(enrolled, ca)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Refusals> {
        self.refusals.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The response and the outcome for the log of an enrollment that ended in `enrolled`.
fn answer_of(enrolled: Result<Enrolled, Refusal>, ca: String) -> (EnrollResponse, String) {
    match enrolled {
        Ok(enrolled) => {
            let tenant = enrolled.tenant.map_or_else(
                || "the default tenant".to_owned(),
                |t| format!("the tenant {t}"),
            );
            let outcome = format!(
                "{} with the roles {} of {tenant}",
                if enrolled.repeat {
                    "enrolled again, the certificate of its first enrollment sent"
                } else {
                    "enrolled"
                },
                enrolled.roles
            );
            let response = EnrollResponse {
                outcome: Some(Outcome::Enrolled(EnrolledMessage {
                    certificate: enrolled.certificate,
                    ca_certificate: ca,
                })),
            };
            (response, outcome)
        }
        Err(Refusal::Token) => (
            refusal(Reason::Token, "the token is not valid"),
            "refused: the token is unknown, used, expired, or revoked, or its secret is wrong"
                .into(),
        ),
        Err(Refusal::Request(why)) => (refusal(Reason::Request, &why), format!("refused: {why}")),
        Err(Refusal::Failed(why)) => (
            refusal(
                Reason::Failed,
                "the hub failed; try again with the same token",
            ),
            format!("failed: {why}"),
        ),
    }
}

/// Whether `response` counts toward the refusals of its source: a refusal of the token or the
/// request, which a guess draws, not one of the bound or a failure of the hub.
fn counts_against(response: &EnrollResponse) -> bool {
    let Some(Outcome::Refusal(refused)) = &response.outcome else {
        return false;
    };
    refused.reason == Reason::Token as i32 || refused.reason == Reason::Request as i32
}

fn refusal(reason: Reason, detail: &str) -> EnrollResponse {
    EnrollResponse {
        outcome: Some(Outcome::Refusal(EnrollRefusal {
            reason: reason.into(),
            detail: detail.to_owned(),
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ten refused requests of one source within a minute refuse it for the rest of that minute,
    // and no other source; the window then counts anew.
    // Verifies: SEC-enrollment-tokens-by-hub-command
    #[test]
    fn ten_refusals_within_a_minute_refuse_the_source_for_the_rest_of_it() {
        let mut refusals = Refusals::default();
        let (one, other): (IpAddr, IpAddr) = ([192, 0, 2, 1].into(), [192, 0, 2, 2].into());
        let start = Instant::now();
        for i in 0..REFUSALS_AT_MOST {
            assert!(!refusals.limited(one, start), "after {i}");
            refusals.refused(one, start + Duration::from_secs(u64::from(i)));
        }
        let late = start + REFUSAL_WINDOW - Duration::from_millis(1);
        assert!(refusals.limited(one, late));
        assert!(!refusals.limited(other, late));
        assert!(!refusals.limited(one, start + REFUSAL_WINDOW));
        refusals.refused(other, start + REFUSAL_WINDOW);
        assert!(!refusals.0.contains_key(&one), "a passed window goes");
        refusals.refused(one, start + REFUSAL_WINDOW);
        assert_eq!(refusals.0[&one].1, 1, "a new window counts anew");
    }

    // The dropped connections are logged once per minute at most, each line with how many were
    // dropped since the last one.
    // Verifies: SEC-enrollment-tokens-by-hub-command
    #[test]
    fn the_drops_are_logged_once_a_minute_with_their_count() {
        let mut drops = Drops::default();
        let start = Instant::now();
        assert_eq!(drops.dropped(start), Some(1));
        for i in 1..100 {
            assert_eq!(drops.dropped(start + Duration::from_millis(i)), None);
        }
        let later = start + DROPS_LOGGED_EVERY - Duration::from_millis(1);
        assert_eq!(drops.dropped(later), None);
        assert_eq!(drops.dropped(start + DROPS_LOGGED_EVERY), Some(101));
        assert_eq!(drops.dropped(start + DROPS_LOGGED_EVERY), None);
    }
}
