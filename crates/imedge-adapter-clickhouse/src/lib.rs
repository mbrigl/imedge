//! The export of the hub's measurements to ClickHouse
//! (DAT-icinga-measurements-optionally-to-clickhouse), which the hub alone wires
//! (ARC-roles-and-protocol-crates §7): [`ClickHouse`] is the port
//! [`MeasurementExport`](imedge_app::export::MeasurementExport) of the application crate.
//!
//! It sends each batch as one request `INSERT INTO <database>.<table> FORMAT JSONEachRow` to the
//! HTTP interface of ClickHouse (§4), with the batch's `insert_deduplication_token` (§7), through
//! `reqwest` on rustls with `ring` (OPS-one-crate-per-port §6). It speaks HTTPS, and plain
//! HTTP only to an address of the loopback (§5); it trusts the CA the configuration names, or the
//! system's trust store where it names none. The user and the password travel in the headers
//! `X-ClickHouse-User` and `X-ClickHouse-Key` alone, never in the URL (§6), and no message of the
//! adapter holds the password: it replaces it wherever an answer of ClickHouse or an error
//! repeats it, and the user where it stands as a word of its own (see [`redacted`]).
//!
//! Every input from ClickHouse names its bound: the adapter keeps about [`ANSWER_AT_MOST`] bytes
//! of an answer, and waits [`ANSWER_WITHIN`] for one.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use imedge_app::export::{ExportBatch, ExportError, MeasurementExport};
use reqwest::header::{CONTENT_TYPE, HeaderValue};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use serde::Serialize;
use uuid::Uuid;

/// The most bytes of an answer of ClickHouse the adapter puts into a message, besides a
/// credential that straddles the bound, which it replaces whole. It reads that many bytes and
/// as many as the longer credential has.
pub const ANSWER_AT_MOST: usize = 1024;

/// How long the adapter waits for a connection to ClickHouse.
pub const CONNECT_WITHIN: Duration = Duration::from_secs(10);

/// How long the adapter waits for ClickHouse to take a batch and answer.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(60);

/// The longest name of a database or a table the adapter takes.
const NAME_AT_MOST: usize = 128;

/// Where the export sends its measurements and as whom.
#[derive(Clone)]
pub struct Settings {
    /// The HTTP interface of ClickHouse, such as `https://clickhouse.example.com:8443`.
    pub url: String,
    pub database: String,
    pub table: String,
    pub user: String,
    pub password: String,
    /// The certificates of the CA that signed the certificate of ClickHouse, a PEM document; the
    /// system's trust store where none.
    pub ca: Option<Vec<u8>>,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("url", &self.url)
            .field("database", &self.database)
            .field("table", &self.table)
            .finish_non_exhaustive()
    }
}

/// The URL of the HTTP interface of ClickHouse, where the export may send to it: an `https`
/// URL, or an `http` URL whose host is an address of the loopback (§5). A URL with a user, a
/// password, a query, or a fragment is refused, so that no credential stands in it (§6).
///
/// # Errors
/// The reason the URL is refused.
pub fn check_url(url: &str) -> Result<reqwest::Url, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("{url} is no URL: {e}"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!(
            "{} names a user or a password; the export sends them in headers alone",
            shown(&parsed)
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(format!(
            "{} has a query or a fragment; the export names its settings itself",
            shown(&parsed)
        ));
    }
    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" if loopback(&parsed) => Ok(parsed),
        "http" => Err(format!(
            "{url} is no https URL, and its host is no address of the loopback; the export \
             speaks plain HTTP to an address of the loopback alone"
        )),
        other => Err(format!(
            "{url} has the scheme {other}; the export speaks https"
        )),
    }
}

/// The URL without its user and password, for a message.
fn shown(url: &reqwest::Url) -> String {
    let mut url = url.clone();
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    url.to_string()
}

/// Whether the host of `url` is an address of the loopback; a name, such as `localhost`, is not.
fn loopback(url: &reqwest::Url) -> bool {
    url.host_str()
        .map(|host| host.trim_start_matches('[').trim_end_matches(']'))
        .and_then(|host| host.parse::<IpAddr>().ok())
        .is_some_and(|ip| ip.is_loopback())
}

/// Whether `name` may name a database or a table of the export: letters, digits, and `_`, not
/// beginning with a digit, so that it stands in the insert statement as it is.
pub fn check_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_AT_MOST
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The adapter of ClickHouse.
pub struct ClickHouse {
    /// The URL of the insert, the statement in its query.
    insert: reqwest::Url,
    user: HeaderValue,
    key: HeaderValue,
    user_name: String,
    password: String,
    client: reqwest::Client,
    runtime: tokio::runtime::Runtime,
}

impl ClickHouse {
    /// The adapter that `settings` names. It opens no connection: the first request does.
    ///
    /// # Errors
    /// When the URL or a name is refused, the CA or the trust store holds no certificate, a
    /// credential cannot stand in a header, or the client cannot be built. No message holds a
    /// credential.
    pub fn new(settings: &Settings) -> Result<Self, String> {
        let mut insert = check_url(&settings.url)?;
        for (what, name) in [("database", &settings.database), ("table", &settings.table)] {
            if !check_name(name) {
                return Err(format!(
                    "the {what} {name:?} is no name of letters, digits, and _ of at most \
                     {NAME_AT_MOST} bytes"
                ));
            }
        }
        insert.query_pairs_mut().append_pair(
            "query",
            &format!(
                "INSERT INTO `{}`.`{}` FORMAT JSONEachRow",
                settings.database, settings.table
            ),
        );
        let user = HeaderValue::from_str(&settings.user)
            .map_err(|_| "the user cannot stand in a header".to_owned())?;
        let mut key = HeaderValue::from_str(&settings.password)
            .map_err(|_| "the password cannot stand in a header".to_owned())?;
        key.set_sensitive(true);
        let roots = roots(settings.ca.as_deref())?;
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let client = reqwest::Client::builder()
            .use_preconfigured_tls(tls)
            .connect_timeout(CONNECT_WITHIN)
            .timeout(ANSWER_WITHIN)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        Ok(ClickHouse {
            insert,
            user,
            key,
            user_name: settings.user.clone(),
            password: settings.password.clone(),
            client,
            runtime,
        })
    }

    fn redacted(&self, text: &str) -> String {
        redacted(text, &self.password, &self.user_name)
    }

    async fn post(&self, batch: &ExportBatch) -> Result<(), ExportError> {
        let mut url = self.insert.clone();
        url.query_pairs_mut()
            .append_pair("insert_deduplication_token", &batch.token);
        let answer = self
            .client
            .post(url)
            .header("X-ClickHouse-User", self.user.clone())
            .header("X-ClickHouse-Key", self.key.clone())
            .header(CONTENT_TYPE, "application/x-ndjson")
            .body(encode(batch))
            .send()
            .await
            .map_err(|e| ExportError::Unreachable(self.redacted(&chain(&e))))?;
        let status = answer.status();
        if status.is_success() {
            return Ok(());
        }
        let longer = self.password.len().max(self.user_name.len());
        let read = read_bounded(answer, ANSWER_AT_MOST.saturating_add(longer)).await;
        let text = self.redacted(cut(
            &read,
            ANSWER_AT_MOST,
            &[&self.password, &self.user_name],
        ));
        let message = format!("{status}: {}", text.trim());
        if status.is_server_error() {
            Err(ExportError::Unreachable(message))
        } else {
            Err(ExportError::Refused(message))
        }
    }
}

impl MeasurementExport for ClickHouse {
    fn send(&self, batch: &ExportBatch) -> Result<(), ExportError> {
        self.runtime.block_on(self.post(batch))
    }
}

/// The roots the adapter trusts: the certificates of `ca`, or the system's trust store.
fn roots(ca: Option<&[u8]>) -> Result<rustls::RootCertStore, String> {
    let mut roots = rustls::RootCertStore::empty();
    match ca {
        Some(ca) => {
            for certificate in CertificateDer::pem_slice_iter(ca) {
                let certificate = certificate.map_err(|e| format!("the CA: {e}"))?;
                roots.add(certificate).map_err(|e| format!("the CA: {e}"))?;
            }
            if roots.is_empty() {
                return Err("the CA holds no certificate".into());
            }
        }
        None => {
            let found = rustls_native_certs::load_native_certs();
            let (added, _) = roots.add_parsable_certificates(found.certs);
            if added == 0 {
                return Err(format!(
                    "the system's trust store holds no certificate{}",
                    found
                        .errors
                        .first()
                        .map(|e| format!(": {e}"))
                        .unwrap_or_default()
                ));
            }
        }
    }
    Ok(roots)
}

/// The error and its causes, as one line without the URL, which holds the statement.
fn chain(error: &reqwest::Error) -> String {
    let kind = if error.is_timeout() {
        "no answer in time"
    } else if error.is_connect() {
        "cannot connect"
    } else {
        "the request failed"
    };
    let mut text = kind.to_owned();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// `text` with the password replaced wherever it stands, and the user where it stands as a word
/// of its own: neither a letter, a digit, `_`, nor `-` stands next to it. A short user
/// name, such as `a`, or one that is a common word, such as `default`, garbles no other word;
/// the user, which the ADR does not count as a secret, stays legible where it is part of a
/// longer word.
pub(crate) fn redacted(text: &str, password: &str, user: &str) -> String {
    let text = if password.is_empty() {
        text.to_owned()
    } else {
        text.replace(password, "<password>")
    };
    if user.is_empty() {
        return text;
    }
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || "_-".contains(c));
    let mut shown = String::with_capacity(text.len());
    let mut rest = 0;
    for (at, _) in text.match_indices(user) {
        let end = at.saturating_add(user.len());
        if at < rest || word(text[..at].chars().next_back()) || word(text[end..].chars().next()) {
            continue;
        }
        shown.push_str(&text[rest..at]);
        shown.push_str("<user>");
        rest = end;
    }
    shown.push_str(&text[rest..]);
    shown
}

/// The first `at_most` bytes of `text`, and more where a credential straddles that bound, so
/// that it is replaced whole and no part of it is shown: the caller reads as many bytes more as
/// the longer credential has, and redacts the part this returns, so that no part of a credential
/// cut by the read comes before the bound.
fn cut<'a>(text: &'a str, at_most: usize, credentials: &[&str]) -> &'a str {
    let mut end = at_most.min(text.len());
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    loop {
        let reach = credentials
            .iter()
            .filter(|c| !c.is_empty())
            .flat_map(|c| text.match_indices(*c))
            .filter(|(at, c)| *at < end && at.saturating_add(c.len()) > end)
            .map(|(at, c)| at.saturating_add(c.len()))
            .max();
        match reach {
            Some(reach) => end = reach,
            None => return &text[..end],
        }
    }
}

/// The first `at_most` bytes of the answer's body.
async fn read_bounded(mut answer: reqwest::Response, at_most: usize) -> String {
    let mut body = Vec::new();
    while body.len() < at_most {
        match answer.chunk().await {
            Ok(Some(chunk)) => {
                let room = at_most.saturating_sub(body.len());
                body.extend_from_slice(&chunk[..chunk.len().min(room)]);
            }
            Ok(None) | Err(_) => break,
        }
    }
    String::from_utf8_lossy(&body).into_owned()
}

/// One row of the table (§8), as `JSONEachRow` writes it.
#[derive(Serialize)]
struct Row<'a> {
    time: String,
    hub: &'a Uuid,
    host: &'a str,
    service: &'a str,
    metric: &'a str,
    value: f64,
    unit: &'a str,
}

/// The body of the insert of `batch`: one line of JSON per measurement.
pub fn encode(batch: &ExportBatch) -> Vec<u8> {
    let mut body = Vec::new();
    for row in &batch.rows {
        let line = Row {
            time: utc_text(row.time_ms),
            hub: &batch.hub,
            host: &row.host,
            service: &row.service,
            metric: &row.metric,
            value: row.value,
            unit: &row.unit,
        };
        // A row of strings and a finite number always serialises.
        if serde_json::to_writer(&mut body, &line).is_ok() {
            body.push(b'\n');
        }
    }
    body
}

/// The time `ms` milliseconds after the Unix epoch as `YYYY-MM-DD hh:mm:ss.mmm` in UTC, the text
/// a column `DateTime64(3, 'UTC')` reads in every format of input.
pub fn utc_text(ms: u64) -> String {
    let (days, rest) = (ms / 86_400_000, ms % 86_400_000);
    let (hour, minute, second, milli) = (
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000,
    );
    // The civil date of a day count, after Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{milli:03}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use imedge_app::export::ExportRow;

    // The time of a row reads as UTC with milliseconds, across a leap day and the epoch.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_time_of_a_row_is_its_utc_text_with_milliseconds() {
        assert_eq!(utc_text(0), "1970-01-01 00:00:00.000");
        assert_eq!(utc_text(1_709_164_800_123), "2024-02-29 00:00:00.123");
        assert_eq!(utc_text(1_795_287_601_000), "2026-11-21 19:00:01.000");
        assert_eq!(utc_text(951_868_799_999), "2000-02-29 23:59:59.999");
        assert_eq!(utc_text(4_107_542_400_000), "2100-03-01 00:00:00.000");
    }

    // §8: each measurement is one line of JSON with the seven columns of the table.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn a_batch_is_one_line_of_json_per_measurement_in_the_columns_of_the_table() {
        let hub = Uuid::from_u128(0x0a4e_255a_3b49_4f9c_9458_1bda_73ad_e4cf);
        let batch = ExportBatch {
            hub,
            token: "t".into(),
            rows: vec![
                ExportRow {
                    time_ms: 1_795_287_601_000,
                    host: "web\"01".into(),
                    service: "ping".into(),
                    metric: "rta".into(),
                    value: 27.075,
                    unit: "ms".into(),
                },
                ExportRow {
                    time_ms: 1_795_287_602_500,
                    host: "web01".into(),
                    service: String::new(),
                    metric: "pl".into(),
                    value: 1e300,
                    unit: "%".into(),
                },
            ],
        };
        let body = String::from_utf8(encode(&batch)).unwrap();
        assert_eq!(
            body,
            "{\"time\":\"2026-11-21 19:00:01.000\",\"hub\":\"0a4e255a-3b49-4f9c-9458-1bda73ade4cf\",\
             \"host\":\"web\\\"01\",\"service\":\"ping\",\"metric\":\"rta\",\"value\":27.075,\
             \"unit\":\"ms\"}\n\
             {\"time\":\"2026-11-21 19:00:02.500\",\"hub\":\"0a4e255a-3b49-4f9c-9458-1bda73ade4cf\",\
             \"host\":\"web01\",\"service\":\"\",\"metric\":\"pl\",\"value\":1e+300,\"unit\":\"%\"}\n"
        );
    }

    const PASSWORD: &str = "export-password-of-the-test";

    // The review of ticket 11 of the hub: an answer is redacted before it is cut, so that a
    // password that straddles the bound shows no part of itself, also where earlier replacements
    // shorten the answer and would pull a password the read cut in two below the bound.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn an_answer_is_redacted_before_it_is_cut() {
        let shown = |raw: &str| redacted(cut(raw, ANSWER_AT_MOST, &[PASSWORD, "u"]), PASSWORD, "u");
        let prefix = &PASSWORD[..10];
        let straddling = format!("{}{PASSWORD}tail", "x".repeat(ANSWER_AT_MOST - 5));
        let text = shown(&straddling);
        assert!(!text.contains(prefix), "{text}");
        assert!(text.ends_with("<password>"), "{text}");
        // The read of ANSWER_AT_MOST and the password's length cut a password in two at its end.
        let many = PASSWORD.repeat(20);
        let filler = "y".repeat(ANSWER_AT_MOST + 3 - many.len());
        let raw = format!("{many}{filler}{}", &PASSWORD[..PASSWORD.len() - 3]);
        assert_eq!(raw.len(), ANSWER_AT_MOST + PASSWORD.len());
        let text = shown(&raw);
        assert!(!text.contains(prefix), "{text}");
        assert!(text.len() <= ANSWER_AT_MOST, "{}", text.len());
    }

    // The review of ticket 11 of the hub: the user is replaced where it stands as a word of its
    // own, so that a short or common user name garbles no other word.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_user_is_replaced_where_it_is_a_word_of_its_own() {
        assert_eq!(
            redacted("Code: 516. a: Authentication failed, a bad key", "", "a"),
            "Code: 516. <user>: Authentication failed, <user> bad key"
        );
        assert_eq!(
            redacted(
                "user default: the default database; defaults",
                "",
                "default"
            ),
            "user <user>: the <user> database; defaults"
        );
        assert_eq!(
            redacted("imedge_export2 and imedge_export.", "", "imedge_export"),
            "imedge_export2 and <user>."
        );
        assert_eq!(
            redacted(&format!("key {PASSWORD}!"), PASSWORD, "export"),
            "key <password>!"
        );
    }

    // The review of ticket 11 of the hub: the settings show neither credential in a message.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_settings_show_no_credential() {
        let settings = Settings {
            url: "https://clickhouse.example.com:8443".into(),
            database: "imedge".into(),
            table: "measurements".into(),
            user: "imedge_export".into(),
            password: PASSWORD.into(),
            ca: None,
        };
        let shown = format!("{settings:?}");
        assert!(shown.contains("measurements"), "{shown}");
        assert!(!shown.contains("imedge_export"), "{shown}");
        assert!(!shown.contains(PASSWORD), "{shown}");
    }

    // §5 and §6: https, or http to an address of the loopback alone; no credential, query, or
    // fragment in the URL.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn the_url_is_https_or_plain_http_to_the_loopback_and_holds_no_credential() {
        for allowed in [
            "https://clickhouse.example.com:8443",
            "https://192.0.2.10:8443/",
            "http://127.0.0.1:8123",
            "http://127.4.5.6:8123/",
            "http://[::1]:8123",
        ] {
            assert!(check_url(allowed).is_ok(), "{allowed}");
        }
        for refused in [
            "http://clickhouse.example.com:8123",
            "http://192.0.2.10:8123",
            "http://localhost:8123",
            "http://[::ffff:127.0.0.1]:8123",
            "ftp://127.0.0.1",
            "https://export:secret@clickhouse.example.com:8443",
            "https://clickhouse.example.com:8443/?password=secret",
            "https://clickhouse.example.com:8443/#x",
            "clickhouse.example.com:8443",
        ] {
            let refusal = check_url(refused).unwrap_err();
            assert!(!refusal.contains("secret"), "{refusal}");
        }
    }

    // A name stands in the insert statement as it is, so that the configuration cannot change
    // the statement.
    // Verifies: DAT-icinga-measurements-optionally-to-clickhouse
    #[test]
    fn a_database_or_table_is_a_plain_name() {
        for name in ["imedge", "measurements", "_x1", "A_b_9"] {
            assert!(check_name(name), "{name}");
        }
        let long = "a".repeat(NAME_AT_MOST + 1);
        for name in [
            "",
            "9x",
            "a.b",
            "a`b",
            "a b",
            "m; DROP TABLE x",
            long.as_str(),
        ] {
            assert!(!check_name(name), "{name}");
        }
    }
}
