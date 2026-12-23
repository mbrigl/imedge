//! The client of the Icinga API, and the receiver of its event stream.
//!
//! The client speaks HTTPS alone, trusts only the CA the hub's configuration names, the CA of the
//! Icinga 2 installation, and authenticates as an API user with its password.
//!
//! The receiver follows the event stream `POST /v1/events` with the type `CheckResult` in a queue
//! of its own name. Each event is a line of JSON; the receiver reads the host, the service (none
//! for a host check), the time the check ended, and the performance data of the check result,
//! and reads the performance data as the spool receiver does ([`crate::perfdata`]), so that both
//! write the same files. A stream that ends or fails is opened again after a pause that grows
//! from one second to [`RECONNECT_AT_MOST`]; Icinga 2 sends an event once, to the queues
//! connected when it happens. An event whose check the receiver wrote at the same time or later
//! already is not written again, such as one a stream sends again after a reconnect.
//!
//! Every input names its bound: an event holds [`EVENT_AT_MOST`] bytes at most, a batch to the
//! sink [`perfdata::BATCH_AT_MOST`] bytes of values, and the receiver keeps the last time of
//! [`CHECKS_AT_MOST`] checks of [`CHECKS_BYTES_AT_MOST`] bytes of names at most, a check of a name
//! longer than [`CHECK_NAME_AT_MOST`] bytes not at all.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use imedge_app::performance::{PerformanceData, PerformanceSink};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use serde_json::Value as Json;

use crate::perfdata::{self, Check};
use crate::spool::Log;

/// The longest event of the stream, in bytes; a longer one is skipped.
pub const EVENT_AT_MOST: usize = 1024 * 1024;

/// How many checks the receiver keeps the time of the last written event of; past it, it forgets
/// them all, and RRD files refuse what is not newer than their last value.
pub const CHECKS_AT_MOST: usize = 100_000;

/// How many bytes the names of the checks the receiver keeps the time of may take together; past
/// it, it forgets them all.
pub const CHECKS_BYTES_AT_MOST: usize = 8 * 1024 * 1024;

/// The longest name of a check, its host and service together in bytes, whose time the receiver
/// keeps; it writes every event of a check of a longer name, and its RRD files refuse what is not
/// newer than their last value.
pub const CHECK_NAME_AT_MOST: usize = 1024;

/// The longest pause before the receiver opens the stream again.
pub const RECONNECT_AT_MOST: Duration = Duration::from_secs(30);

/// How long the client waits for the API to answer a request, the headers of the stream among
/// them.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// How long the stream may stay silent before the receiver opens it again; Icinga 2 sends no
/// keepalive, so a quiet installation reconnects this often.
pub const SILENCE_AT_MOST: Duration = Duration::from_secs(300);

/// Where the API is and how the hub authenticates there.
#[derive(Clone)]
pub struct ApiSettings {
    /// The base of the API, such as `https://icinga.example.com:5665`.
    pub url: String,
    pub user: String,
    pub password: String,
    /// The certificates of the CA that signed the API's certificate, a PEM document.
    pub ca: Vec<u8>,
}

impl std::fmt::Debug for ApiSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiSettings")
            .field("url", &self.url)
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

/// The client of the Icinga API.
pub struct IcingaApi {
    base: reqwest::Url,
    user: String,
    password: String,
    client: reqwest::Client,
}

impl IcingaApi {
    /// The client of the API that `settings` names.
    ///
    /// # Errors
    /// When the URL is no `https` URL, the CA holds no certificate, or the client cannot be
    /// built.
    pub fn new(settings: &ApiSettings) -> Result<Self, String> {
        let base = reqwest::Url::parse(&settings.url)
            .map_err(|e| format!("the API's URL {}: {e}", settings.url))?;
        if base.scheme() != "https" {
            return Err(format!(
                "the API's URL {} must be https: the Icinga API speaks TLS alone",
                settings.url
            ));
        }
        let mut roots = rustls::RootCertStore::empty();
        for certificate in CertificateDer::pem_slice_iter(&settings.ca) {
            let certificate = certificate.map_err(|e| format!("the API's CA: {e}"))?;
            roots
                .add(certificate)
                .map_err(|e| format!("the API's CA: {e}"))?;
        }
        if roots.is_empty() {
            return Err("the API's CA holds no certificate".into());
        }
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(tls)
            .connect_timeout(ANSWER_WITHIN)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(IcingaApi {
            base,
            user: settings.user.clone(),
            password: settings.password.clone(),
            client,
        })
    }

    /// The base of the API.
    pub(crate) fn base(&self) -> &reqwest::Url {
        &self.base
    }

    /// The HTTP client.
    pub(crate) fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// `request` with the API user's basic authentication.
    pub(crate) fn authorised(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        request.basic_auth(&self.user, Some(&self.password))
    }

    /// Opens the event stream of the types `types` in the queue `queue`.
    ///
    /// # Errors
    /// When the API cannot be reached, refuses the request, or does not answer in time.
    pub async fn events(&self, queue: &str, types: &[&str]) -> Result<Events, String> {
        let url = self.base.join("v1/events").map_err(|e| e.to_string())?;
        let request = self
            .client
            .post(url)
            .basic_auth(&self.user, Some(&self.password))
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .body(serde_json::json!({ "queue": queue, "types": types }).to_string());
        let response = tokio::time::timeout(ANSWER_WITHIN, request.send())
            .await
            .map_err(|_| format!("no answer within {} seconds", ANSWER_WITHIN.as_secs()))?
            .map_err(|e| e.to_string())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("the API answers {status}"));
        }
        Ok(Events {
            response,
            buffer: Vec::new(),
            skipping: false,
        })
    }
}

/// The lines of an event stream.
pub struct Events {
    response: reqwest::Response,
    buffer: Vec<u8>,
    /// Whether the rest of an event longer than [`EVENT_AT_MOST`] is being dropped.
    skipping: bool,
}

/// What a read of the stream gave.
pub enum Read {
    /// The whole events that arrived, each a line, and how many were longer than the bound.
    Events(Vec<Vec<u8>>, usize),
    /// The stream ended.
    End,
}

impl Events {
    /// The events of the next piece of the stream; waits up to [`SILENCE_AT_MOST`] for it.
    ///
    /// # Errors
    /// When the stream fails or stays silent.
    pub async fn read(&mut self) -> Result<Read, String> {
        let chunk = tokio::time::timeout(SILENCE_AT_MOST, self.response.chunk())
            .await
            .map_err(|_| {
                format!(
                    "the stream was silent for {} seconds",
                    SILENCE_AT_MOST.as_secs()
                )
            })?
            .map_err(|e| e.to_string())?;
        let Some(chunk) = chunk else {
            return Ok(Read::End);
        };
        let mut events = Vec::new();
        let mut long = 0;
        for piece in chunk.split_inclusive(|b| *b == b'\n') {
            let whole = piece.last() == Some(&b'\n');
            if self.skipping {
                self.skipping = !whole;
                continue;
            }
            self.buffer.extend_from_slice(piece);
            if self.buffer.len() > EVENT_AT_MOST + 1 {
                self.buffer.clear();
                self.skipping = !whole;
                long += 1;
                continue;
            }
            if whole {
                self.buffer.pop();
                let event = std::mem::take(&mut self.buffer);
                if !event.iter().all(u8::is_ascii_whitespace) {
                    events.push(event);
                }
            }
        }
        Ok(Read::Events(events, long))
    }
}

/// What the receiver of the event stream counted.
#[derive(Debug, Default)]
pub struct StreamCounters {
    pub events: AtomicU64,
    /// Events of a check at a time it wrote already, not written again.
    pub repeated: AtomicU64,
    /// Events that are no check result with performance data the receiver can read.
    pub skipped: AtomicU64,
    pub connections: AtomicU64,
}

/// The receiver of the event stream of the Icinga API.
pub struct StreamReceiver {
    api: IcingaApi,
    queue: String,
    sink: Arc<dyn PerformanceSink>,
    log: Log,
    /// The time of the last written event of each check.
    last: Mutex<Seen>,
    pub counters: StreamCounters,
}

/// The time of the last written event of each check, by host and service, and the bytes of their
/// names.
#[derive(Default)]
struct Seen {
    times: HashMap<(String, Option<String>), u64>,
    bytes: usize,
}

impl StreamReceiver {
    pub fn new(api: IcingaApi, queue: String, sink: Arc<dyn PerformanceSink>) -> Self {
        StreamReceiver {
            api,
            queue,
            sink,
            log: Arc::new(|line: &str| eprintln!("{line}")),
            last: Mutex::new(Seen::default()),
            counters: StreamCounters::default(),
        }
    }

    /// The receiver, logging each line through `log` instead of standard error; a hook for tests,
    /// which only the feature `testing` brings.
    #[cfg(feature = "testing")]
    #[must_use]
    pub fn with_log(mut self, log: Log) -> Self {
        self.log = log;
        self
    }

    /// Follows the stream until `stop` is set, opening it again after each end or failure.
    pub async fn run(&self, stop: &AtomicBool) {
        let mut pause = Duration::from_secs(1);
        while !stop.load(Ordering::Relaxed) {
            match self.follow(stop).await {
                Ok(true) => pause = Duration::from_secs(1),
                Ok(false) => {}
                Err(why) => (self.log)(&format!(
                    "<4>imedge-hub: the event stream of the Icinga API: {why}; opening it again \
                     in {} seconds",
                    pause.as_secs()
                )),
            }
            let mut waited = Duration::ZERO;
            while waited < pause && !stop.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(100)).await;
                waited += Duration::from_millis(100);
            }
            pause = (pause * 2).min(RECONNECT_AT_MOST);
        }
    }

    /// Follows one stream until it ends, fails, or `stop` is set; true where it delivered an
    /// event.
    ///
    /// # Errors
    /// Why the stream could not be opened, failed, or its values could not be written.
    pub async fn follow(&self, stop: &AtomicBool) -> Result<bool, String> {
        let mut events = self.api.events(&self.queue, &["CheckResult"]).await?;
        self.counters.connections.fetch_add(1, Ordering::Relaxed);
        let mut delivered = false;
        while !stop.load(Ordering::Relaxed) {
            let (lines, long) = match events.read().await? {
                Read::End => return Ok(delivered),
                Read::Events(lines, long) => (lines, long),
            };
            if long > 0 {
                self.counters
                    .skipped
                    .fetch_add(long as u64, Ordering::Relaxed);
                (self.log)(&format!(
                    "<4>imedge-hub: {long} events of the Icinga API are longer than \
                     {EVENT_AT_MOST} bytes and are skipped"
                ));
            }
            delivered |= !lines.is_empty();
            let mut data = Vec::new();
            let mut bytes = 0;
            for line in &lines {
                let values = self.read_event(line);
                bytes += values.iter().map(perfdata::size).sum::<usize>();
                data.extend(values);
                if bytes >= perfdata::BATCH_AT_MOST {
                    self.sink
                        .take(std::mem::take(&mut data))
                        .map_err(|e| e.to_string())?;
                    bytes = 0;
                }
            }
            if !data.is_empty() {
                self.sink.take(data).map_err(|e| e.to_string())?;
            }
        }
        Ok(delivered)
    }

    /// The values of the event where it is a check result of a time not written yet for its
    /// check.
    fn read_event(&self, line: &[u8]) -> Vec<PerformanceData> {
        self.counters.events.fetch_add(1, Ordering::Relaxed);
        let Some((check, at)) = check_result(line) else {
            self.counters.skipped.fetch_add(1, Ordering::Relaxed);
            return Vec::new();
        };
        let key = (check.host.clone(), check.service.clone());
        let mut last = imedge_app::sync::lock(&self.last);
        if last.times.get(&key).is_some_and(|seen| *seen >= at) {
            self.counters.repeated.fetch_add(1, Ordering::Relaxed);
            return Vec::new();
        }
        let parsed = perfdata::parse(
            &check.perfdata,
            &Check {
                host: &check.host,
                service: check.service.as_deref(),
                command: None,
            },
            at,
        );
        let values = match parsed {
            Ok(values) => values,
            Err(why) => {
                self.counters.skipped.fetch_add(1, Ordering::Relaxed);
                (self.log)(&format!(
                    "<4>imedge-hub: the check result of {} {}: {why}",
                    shown(&check.host),
                    shown(check.service.as_deref().unwrap_or(""))
                ));
                return Vec::new();
            }
        };
        last.remember(key, at);
        values
    }
}

impl Seen {
    /// Keeps `at` as the last time of the check `key`, where its name is short enough; forgets
    /// every check first where the bounds would be passed.
    fn remember(&mut self, key: (String, Option<String>), at: u64) {
        let name = key.0.len() + key.1.as_ref().map_or(0, String::len);
        if name > CHECK_NAME_AT_MOST {
            return;
        }
        if !self.times.contains_key(&key)
            && (self.times.len() >= CHECKS_AT_MOST || self.bytes + name > CHECKS_BYTES_AT_MOST)
        {
            self.times.clear();
            self.bytes = 0;
        }
        if self.times.insert(key, at).is_none() {
            self.bytes += name;
        }
    }
}

/// At most the first [`CHECK_NAME_AT_MOST`] bytes of `name`, for a line of the log.
fn shown(name: &str) -> &str {
    let mut end = name.len().min(CHECK_NAME_AT_MOST);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

/// A check result of the stream: its host, service, and performance data.
struct CheckResult {
    host: String,
    service: Option<String>,
    perfdata: String,
}

/// The check result an event holds, with the second its check ended; none where the event is
/// no check result, or one without performance data.
fn check_result(line: &[u8]) -> Option<(CheckResult, u64)> {
    let event: Json = serde_json::from_slice(line).ok()?;
    if event.get("type")?.as_str()? != "CheckResult" {
        return None;
    }
    let host = event.get("host")?.as_str()?.to_owned();
    let service = match event.get("service") {
        Some(Json::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    };
    let result = event.get("check_result")?;
    let end = result.get("execution_end")?.as_f64()?;
    if !end.is_finite() || end < 0.0 {
        return None;
    }
    // The second the check ended, as the perfdata writer of Icinga 2 writes it.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a finite time after the epoch"
    )]
    let at = end.floor() as u64;
    let values: Vec<String> = match result.get("performance_data")? {
        Json::Array(items) => items.iter().filter_map(perfdata_text).collect(),
        Json::String(text) => vec![text.clone()],
        _ => return None,
    };
    if values.is_empty() {
        return None;
    }
    Some((
        CheckResult {
            host,
            service,
            perfdata: values.join(" "),
        },
        at,
    ))
}

/// A value of the performance data as the check's output writes it: the text Icinga 2 keeps,
/// or a parsed value written back as `'<label>'=<value><unit>`, `c` for a counter.
fn perfdata_text(item: &Json) -> Option<String> {
    match item {
        Json::String(text) => Some(text.clone()),
        Json::Object(value) => {
            let label = value.get("label")?.as_str()?;
            let number = value.get("value")?.as_f64()?;
            let unit = if value.get("counter").and_then(Json::as_bool) == Some(true) {
                "c"
            } else {
                value.get("unit").and_then(Json::as_str).unwrap_or("")
            };
            Some(format!("'{label}'={number}{unit}"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Verifies: API-mixed-operation-compatible
    #[test]
    fn a_check_result_gives_its_host_service_time_and_performance_data() {
        let event = br#"{"type":"CheckResult","host":"web01","service":"ping",
            "check_result":{"execution_end":1795287601.73,
            "performance_data":["rta=0.05ms;3000;5000;0","pl=0%;80;100;0",
            {"type":"PerfdataValue","label":"in","value":5,"counter":true}]}}"#;
        let (check, at) = check_result(event).unwrap();
        assert_eq!(at, 1_795_287_601);
        assert_eq!(check.host, "web01");
        assert_eq!(check.service.as_deref(), Some("ping"));
        assert_eq!(
            check.perfdata,
            "rta=0.05ms;3000;5000;0 pl=0%;80;100;0 'in'=5c"
        );
        let host = br#"{"type":"CheckResult","host":"web01","service":"",
            "check_result":{"execution_end":5,"performance_data":["rta=1ms"]}}"#;
        assert_eq!(check_result(host).unwrap().0.service, None);
        for none in [
            &br#"{"type":"StateChange","host":"web01"}"#[..],
            br#"{"type":"CheckResult","host":"web01","check_result":{"execution_end":5,"performance_data":[]}}"#,
            br#"{"type":"CheckResult","host":"web01","check_result":{"execution_end":-5,"performance_data":["a=1"]}}"#,
            b"not json",
        ] {
            assert!(check_result(none).is_none());
        }
    }

    // The review of ticket 10 of the hub: the times the receiver keeps take bounded memory, in
    // names and in bytes; a check of a name past the bound is not kept.
    // Verifies: ARC-roles-and-protocol-crates
    #[test]
    fn the_last_times_of_the_checks_are_bounded_in_bytes() {
        let mut seen = Seen::default();
        seen.remember(("h".repeat(CHECK_NAME_AT_MOST + 1), None), 1);
        assert!(seen.times.is_empty());
        let host = "h".repeat(CHECK_NAME_AT_MOST - 10);
        let fit = CHECKS_BYTES_AT_MOST / CHECK_NAME_AT_MOST;
        for n in 0..fit {
            seen.remember((host.clone(), Some(format!("{n:010}"))), 1);
        }
        assert_eq!(seen.times.len(), fit);
        assert_eq!(seen.bytes, fit * CHECK_NAME_AT_MOST);
        // A check seen again takes no more bytes; a new one past the bound forgets the rest.
        seen.remember((host.clone(), Some(format!("{:010}", 0))), 2);
        assert_eq!(seen.bytes, fit * CHECK_NAME_AT_MOST);
        seen.remember((host.clone(), Some("x".repeat(10))), 1);
        assert_eq!(seen.times.len(), 1);
        assert_eq!(seen.bytes, CHECK_NAME_AT_MOST);
        assert_eq!(shown(&"h".repeat(5000)).len(), CHECK_NAME_AT_MOST);
    }
}
