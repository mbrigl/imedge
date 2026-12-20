//! The node's side of the renewal of its certificate of the hub's CA over its hub link
//! (SEC-tokens-name-node-until-switch §9, API-node-renews-over-hub-link).
//!
//! Once two thirds of the certificate's validity have passed, and where the hub's welcome names the
//! message kind of the renewal, the node asks the composition for a request of a new key with its
//! UUID, sends it over the link, and hands the renewed certificate back to the composition, which
//! checks it against the new key and keeps both in place of the current ones. The node then ends
//! the link once, and the next link, at once, presents the renewed certificate. A renewal that
//! fails, by a refusal, no answer within [`RENEWAL_DEADLINE`], or a certificate the composition
//! does not keep, leaves the current certificate in use, and the node renews again after
//! [`RENEWAL_RETRY`] on the same link, or at once on its next link, with a request of the same key,
//! so that a hub that issued for a lost answer sends the same certificate again, on the same link
//! as on the next. A hub that refuses for good ends the renewal: the node must enroll again. A node
//! whose certificate has expired renews nothing: its hub refuses the certificate, and it must
//! enroll again with a new token. Where the renewal is due and the hub's welcome does not name it,
//! the node warns once per link that its certificate expires unrenewed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use imedge_app::peer::VerifiedPeers;
use imedge_link::v1::frame::Message;
use imedge_link::v1::{CertificateRenewed, RenewCertificate};
use rustls::ClientConfig;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, timeout};

/// How long the node waits for the hub's answer to its request.
pub const RENEWAL_DEADLINE: Duration = Duration::from_secs(30);

/// How long the node waits after a renewal failed before it tries again on the same link.
pub const RENEWAL_RETRY: Duration = Duration::from_secs(15 * 60);

/// When a certificate of the hub link is due for renewal, and when it expires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    /// When two thirds of its validity have passed.
    pub renewal_at: SystemTime,
    /// When it stops being valid.
    pub not_after: SystemTime,
}

/// The TLS of the hub link that presents a renewed certificate.
#[derive(Clone)]
pub struct LinkTls {
    pub client: Arc<ClientConfig>,
    pub verified: Arc<dyn VerifiedPeers>,
}

/// What the renewal needs of the composition, which keeps the certificate and the key of the hub
/// link in its files.
pub trait Renewing: Send + Sync {
    /// When the certificate the node holds now is due for renewal, and when it expires.
    fn due(&self) -> Due;

    /// A PKCS #10 request, as a PEM document, of a new ECDSA P-256 key with the node's UUID. The
    /// key never leaves the node; it is kept until [`Renewing::keep`] keeps a certificate of it,
    /// and each request until then is of the same key.
    ///
    /// # Errors
    /// When no key or request can be made.
    fn request(&self) -> Result<String, String>;

    /// Checks that `certificate`, the hub's answer, is a certificate of the hub link's CA for the
    /// node's UUID and the key of the last request, with the roles of the current certificate, and
    /// keeps both in place of the current ones; returns the TLS of the next link.
    ///
    /// # Errors
    /// When the certificate does not hold, or the files cannot be written; the current certificate
    /// and key stay then, and so does the new key.
    fn keep(&self, certificate: &str) -> Result<LinkTls, String>;
}

/// The renewal of the node's certificate over its hub link: the composition's part, the TLS of
/// a renewed certificate, which the next link takes up, and whether the hub refused for good.
pub struct Renewal {
    renewing: Arc<dyn Renewing>,
    next: Mutex<Option<LinkTls>>,
    refused_for_good: AtomicBool,
}

impl Renewal {
    /// The renewal of `renewing`, which tries again [`RENEWAL_RETRY`] after a failure.
    pub fn new(renewing: Arc<dyn Renewing>) -> Self {
        Renewal {
            renewing,
            next: Mutex::new(None),
            refused_for_good: AtomicBool::new(false),
        }
    }

    /// Whether the certificate the node holds has expired at `now`.
    pub fn expired(&self, now: SystemTime) -> bool {
        now >= self.renewing.due().not_after
    }

    /// The TLS of the certificate renewed since the last call, which the next link presents.
    pub(crate) fn take_renewed(&self) -> Option<LinkTls> {
        self.next
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// When the link renews the certificate: at once or when it is due, as the node's clock says;
    /// none where it has expired, or the hub refused for good to renew it.
    fn at(&self) -> Option<Instant> {
        if self.refused_for_good.load(Ordering::Acquire) {
            return None;
        }
        let now = SystemTime::now();
        let due = self.renewing.due();
        if now >= due.not_after {
            return None;
        }
        let wait = due.renewal_at.duration_since(now).unwrap_or_default();
        Some(Instant::now() + wait)
    }
}

/// A renewal that runs on a link, which the link's reader polls.
pub(crate) type Running = std::pin::Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;

/// The state of the renewal on one link: whether the hub takes the renewal, when it renews next,
/// or warns once where the hub does not take it, the renewal that runs, and the request whose
/// answer it waits for, with the id of the request.
pub(crate) struct OnLink {
    renewal: Option<Arc<Renewal>>,
    takes: bool,
    pub(crate) at: Option<Instant>,
    pub(crate) running: Option<Running>,
    waiting: Option<(u64, oneshot::Sender<CertificateRenewed>)>,
    id: u64,
}

impl OnLink {
    /// The renewal of a link, where the node renews and the hub `takes` the renewal, as its
    /// welcome says.
    pub(crate) fn new(renewal: Option<&Arc<Renewal>>, takes: bool) -> Self {
        let renewal = renewal.cloned();
        OnLink {
            at: renewal.as_ref().and_then(|renewal| renewal.at()),
            renewal,
            takes,
            running: None,
            waiting: None,
            id: 0,
        }
    }

    /// Whether the link takes the hub's answers to renewals.
    pub(crate) fn renews(&self) -> bool {
        self.takes && self.renewal.is_some()
    }

    /// Starts the renewal that is due: makes the request on a blocking thread, sends it through
    /// `first`, waits for the answer, and has the composition keep the certificate. Where the hub
    /// does not take the renewal, warns once that the certificate expires unrenewed.
    pub(crate) fn start(&mut self, first: mpsc::Sender<Message>) {
        self.at = None;
        let Some(renewal) = self.renewal.clone() else {
            return;
        };
        if !self.takes {
            let left = renewal
                .renewing
                .due()
                .not_after
                .duration_since(SystemTime::now())
                .unwrap_or_default();
            eprintln!(
                "<4>imedge: the certificate of the hub link is due for renewal, but the hub does \
                 not renew certificates over the link; it expires in {} days, and the node must \
                 then enroll again with a new token",
                left.as_secs() / 86_400
            );
            return;
        }
        self.id = self.id.wrapping_add(1);
        let (id, (answered, answer)) = (self.id, oneshot::channel());
        self.waiting = Some((id, answered));
        self.running = Some(Box::pin(async move {
            let renewing = renewal.renewing.clone();
            let request = tokio::task::spawn_blocking(move || renewing.request())
                .await
                .map_err(|e| e.to_string())??;
            let deadline_ms = u32::try_from(RENEWAL_DEADLINE.as_millis()).unwrap_or(u32::MAX);
            first
                .send(Message::RenewCertificate(RenewCertificate {
                    id,
                    deadline_ms,
                    certificate_request: request,
                }))
                .await
                .map_err(|_| "the link ended".to_owned())?;
            let answer = timeout(RENEWAL_DEADLINE, answer)
                .await
                .map_err(|_| {
                    format!(
                        "the hub sent no answer within {} seconds",
                        RENEWAL_DEADLINE.as_secs()
                    )
                })?
                .map_err(|_| "the link ended".to_owned())?;
            if answer.enroll_again {
                renewal.refused_for_good.store(true, Ordering::Release);
            }
            if !answer.refused.is_empty() {
                return Err(format!("the hub refused: {}", answer.refused));
            }
            let renewing = renewal.renewing.clone();
            let tls = tokio::task::spawn_blocking(move || renewing.keep(&answer.certificate))
                .await
                .map_err(|e| e.to_string())??;
            *renewal.next.lock().unwrap_or_else(PoisonError::into_inner) = Some(tls);
            Ok(())
        }));
    }

    /// Hands the hub's answer `answer` to the renewal that waits for it; an answer of no request
    /// that waits, such as one past its deadline, is dropped.
    pub(crate) fn answered(&mut self, answer: CertificateRenewed) {
        match self.waiting.take() {
            Some((id, waiting)) if id == answer.id => {
                let _ = waiting.send(answer);
            }
            other => {
                self.waiting = other;
                eprintln!(
                    "<4>imedge: dropped the hub's answer to the renewal {}, which no request \
                     waits for",
                    answer.id
                );
            }
        }
    }

    /// The renewal ended with `result`: logs it, and sets when the link renews next, at the
    /// renewed certificate's renewal or after the retry. Returns whether the node kept a renewed
    /// certificate, so that the link ends once and the next one presents it.
    pub(crate) fn ended(&mut self, result: Result<(), String>) -> bool {
        self.running = None;
        self.waiting = None;
        if self.renewal.is_none() {
            return false;
        }
        match result {
            Ok(()) => {
                eprintln!(
                    "<5>imedge: renewed the certificate of the hub link for a new key; the node \
                     ends the link and links again with it"
                );
                self.at = self.renewal.as_ref().and_then(|renewal| renewal.at());
                return true;
            }
            Err(why)
                if self
                    .renewal
                    .as_ref()
                    .is_some_and(|renewal| renewal.refused_for_good.load(Ordering::Acquire)) =>
            {
                eprintln!(
                    "<3>imedge: cannot renew the certificate of the hub link: {why}; the node \
                     renews it no more, keeps it until it expires, and must enroll again with a \
                     new token: imedge enroll"
                );
                self.at = None;
            }
            Err(why) => {
                eprintln!(
                    "<4>imedge: cannot renew the certificate of the hub link: {why}; the node \
                     keeps its certificate and key and renews again in {} seconds or on its next \
                     link",
                    RENEWAL_RETRY.as_secs()
                );
                self.at = Some(Instant::now() + RENEWAL_RETRY);
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    /// A certificate that is due and expires as `Due` says. It makes a request only where
    /// `requests` holds and fails the test otherwise, and it keeps no certificate.
    struct Certificate {
        due: Due,
        requests: bool,
    }

    impl Renewing for Certificate {
        fn due(&self) -> Due {
            self.due
        }

        fn request(&self) -> Result<String, String> {
            assert!(self.requests, "the node makes no request");
            Ok("a request".into())
        }

        fn keep(&self, _: &str) -> Result<LinkTls, String> {
            Err("no certificate to keep".into())
        }
    }

    fn renewal(renewal_at: SystemTime, not_after: SystemTime, requests: bool) -> Arc<Renewal> {
        let due = Due {
            renewal_at,
            not_after,
        };
        Arc::new(Renewal::new(Arc::new(Certificate { due, requests })))
    }

    // A link renews a certificate that is due at once, and none that has expired.
    // Verifies: SEC-tokens-name-node-until-switch, API-node-renews-over-hub-link
    #[test]
    fn a_link_renews_a_due_certificate_and_no_expired_one() {
        let now = SystemTime::now();
        let due = renewal(now - HOUR, now + HOUR, false);
        assert!(OnLink::new(Some(&due), true).at.is_some());
        let expired = renewal(now - 2 * HOUR, now - HOUR, false);
        assert!(OnLink::new(Some(&expired), true).at.is_none());
    }

    // Where the hub does not take the renewal, the renewal that is due runs nothing, makes no
    // request, and is not due again on the link.
    // Verifies: API-node-renews-over-hub-link
    #[tokio::test]
    async fn a_renewal_the_hub_does_not_take_runs_nothing() {
        let now = SystemTime::now();
        let due = renewal(now - HOUR, now + HOUR, false);
        let (first, mut sent) = mpsc::channel(1);
        let mut link = OnLink::new(Some(&due), false);
        link.start(first);
        assert!(link.running.is_none() && link.at.is_none());
        assert!(
            sent.recv().await.is_none(),
            "nothing is sent, nor can be later"
        );
    }

    // A refusal for good ends the renewal: neither the link nor the next one renews again. After
    // another refusal both do.
    // Verifies: API-node-renews-over-hub-link
    #[tokio::test]
    async fn a_refusal_for_good_alone_ends_the_renewal_on_every_link() {
        for enroll_again in [true, false] {
            let now = SystemTime::now();
            let due = renewal(now - HOUR, now + HOUR, true);
            let (first, mut sent) = mpsc::channel(1);
            let mut link = OnLink::new(Some(&due), true);
            link.start(first);
            let mut running = link.running.take().expect("the renewal runs");
            let request = tokio::select! {
                ended = &mut running => panic!("ended without an answer: {ended:?}"),
                request = sent.recv() => request,
            };
            let Some(Message::RenewCertificate(request)) = request else {
                panic!("a request to renew, not {request:?}");
            };
            link.answered(CertificateRenewed {
                id: request.id,
                certificate: String::new(),
                refused: "refused".into(),
                enroll_again,
            });
            assert!(!link.ended(running.await));
            assert_eq!(link.at.is_none(), enroll_again, "on the same link");
            let next = OnLink::new(Some(&due), true);
            assert_eq!(next.at.is_none(), enroll_again, "on the next link");
        }
    }
}
