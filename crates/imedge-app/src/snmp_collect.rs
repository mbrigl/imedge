//! The poll collector of the SNMP scenarios: it asks the SNMP port for the objects of a scenario's
//! request and returns the raw values of each target, named by object identifier. It maps nothing
//! (ARC-protocol-neutral-scenarios §2) and only reads (SEC-device-access-read-only).

use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use imedge_domain::scenario::raw;
use imedge_domain::{Quirks, RawValue, RawValues, Request, SnmpContext, SnmpRequest, Target};

use crate::Answer;
use crate::ports::{PollCollector, SnmpPort};
use crate::snmp::{Oid, SnmpCredential, SnmpOperation, SnmpTarget, SnmpValue, VarBind, raw_values};

/// The port of a target that names none.
const SNMP_PORT: u16 = 161;

/// The most rows the walk of one table column returns, which bounds its memory.
const ROWS_PER_COLUMN: usize = 100_000;

/// Polls SNMP scenarios through the SNMP port, with the credential of each target and the quirks
/// of its device profile.
pub struct SnmpPollCollector {
    port: Arc<dyn SnmpPort>,
    credentials: HashMap<Target, Arc<SnmpCredential>>,
    max_repetitions: u32,
    quirks: HashMap<Target, Quirks>,
    contexts: HashMap<Target, Vec<SnmpContext>>,
}

impl SnmpPollCollector {
    /// A collector for the targets that `credentials` names. A table is walked with getBulk
    /// requests of `max_repetitions` rows for all its columns at once.
    pub fn new(
        port: Arc<dyn SnmpPort>,
        credentials: HashMap<Target, Arc<SnmpCredential>>,
        max_repetitions: u32,
    ) -> Self {
        SnmpPollCollector {
            port,
            credentials,
            max_repetitions: max_repetitions.max(1),
            quirks: HashMap::new(),
            contexts: HashMap::new(),
        }
    }

    /// The collector with the SNMP contexts of each target besides the default one, such as the
    /// contexts of its VRFs or its VDOMs, which a request in contexts asks too. An SNMPv3 request
    /// names the context in its context name, or in the user name where the target's profile has
    /// a rule of users. An SNMPv1 or SNMPv2c target asks its default context alone, unless its
    /// profile asks contexts over communities too: the profile's rule of a community that names
    /// a context stays data until a public source or a device confirms it for those contexts.
    #[must_use]
    pub fn with_contexts(mut self, contexts: HashMap<Target, Vec<SnmpContext>>) -> Self {
        self.contexts = contexts;
        self
    }

    /// The collector with the quirks of each target's device profile: a target's limit of rows
    /// per getBulk request caps the collector's, and its own timeout replaces the adapter's, for
    /// it alone.
    #[must_use]
    pub fn with_quirks(mut self, quirks: HashMap<Target, Quirks>) -> Self {
        self.quirks = quirks;
        self
    }

    /// The rows one getBulk request asks the target for: the collector's, capped by the
    /// target's profile.
    fn max_repetitions(&self, target: &Target) -> u32 {
        self.quirks
            .get(target)
            .and_then(|q| q.max_repetitions)
            .map_or(self.max_repetitions, |cap| cap.min(self.max_repetitions))
            .max(1)
    }

    fn snmp_target(&self, target: &Target) -> Option<SnmpTarget> {
        let credential = self.credentials.get(target)?;
        Some(SnmpTarget {
            timeout: self.quirks.get(target).and_then(|q| q.timeout),
            address: SocketAddr::new(target.address, target.port.unwrap_or(SNMP_PORT)),
            credential: Arc::clone(credential),
        })
    }

    /// Asks the targets for the objects of a request; `answers` holds what each answered of
    /// it, its default context and each further context asked joined.
    fn ask(
        &self,
        request: &SnmpRequest,
        targets: &[(usize, SnmpTarget)],
        polled: &[Target],
        raw: &mut [RawValues],
        answers: &mut [Answer],
    ) {
        match request {
            SnmpRequest::Get(oids) => self.get(oids, targets, raw, answers),
            SnmpRequest::Table(columns) => self.table(columns, targets, polled, raw, answers),
            SnmpRequest::InContexts(request) => {
                self.ask(request, targets, polled, raw, answers);
                self.ask_contexts(request, targets, polled, raw, answers);
            }
        }
    }

    /// Asks each further SNMP context of the targets for the objects of a request, and adds what
    /// a context answered to its target's raw values after the context's name and VRF. Each
    /// context's answer joins its target's ([`Answer::join`]), so a target one of whose contexts
    /// gave no whole answer answered the request in part.
    fn ask_contexts(
        &self,
        request: &SnmpRequest,
        targets: &[(usize, SnmpTarget)],
        polled: &[Target],
        raw: &mut [RawValues],
        target_answers: &mut [Answer],
    ) {
        let mut owners: Vec<(usize, &SnmpContext)> = Vec::new();
        let mut asked: Vec<(usize, SnmpTarget)> = Vec::new();
        let mut asked_as: Vec<Target> = Vec::new();
        for (index, snmp) in targets {
            let target = polled[*index];
            let quirks = self.quirks.get(&target);
            let community = quirks
                .filter(|q| q.context_over_community)
                .and_then(|q| q.context.as_ref());
            let user = quirks.and_then(|q| q.context_user.as_ref());
            for context in self.contexts.get(&target).into_iter().flatten() {
                // A context that the target's credential cannot name, such as a VDOM whose user
                // would exceed the 32 octets of a USM user name, is not asked.
                let Ok(Some(credential)) =
                    snmp.credential.in_context(&context.name, community, user)
                else {
                    continue;
                };
                asked.push((
                    asked.len(),
                    SnmpTarget {
                        credential: Arc::new(credential),
                        ..snmp.clone()
                    },
                ));
                asked_as.push(target);
                owners.push((*index, context));
            }
        }
        if asked.is_empty() {
            return;
        }
        let mut found = vec![RawValues::new(); asked.len()];
        let mut answers = vec![Answer::None; asked.len()];
        self.ask(request, &asked, &asked_as, &mut found, &mut answers);
        for (((index, context), values), answer) in owners.into_iter().zip(found).zip(answers) {
            target_answers[index] = target_answers[index].join(answer);
            if values.is_empty() {
                continue;
            }
            let text = |t: &str| RawValue::Octets(t.as_bytes().to_vec());
            raw[index].push((raw::SNMP_CONTEXT.to_owned(), text(&context.name)));
            raw[index].push((raw::VRF.to_owned(), text(&context.vrf)));
            raw[index].extend(values);
        }
    }

    fn get(
        &self,
        oids: &[Vec<u32>],
        targets: &[(usize, SnmpTarget)],
        raw: &mut [RawValues],
        answers: &mut [Answer],
    ) {
        let operation = SnmpOperation::Get(oids.iter().cloned().map(Oid::new).collect());
        let (indices, snmp): (Vec<usize>, Vec<SnmpTarget>) = targets.iter().cloned().unzip();
        for (index, answer) in indices.into_iter().zip(self.port.query(&operation, &snmp)) {
            if let Ok(bindings) = answer {
                raw[index] = raw_values(&bindings);
                answers[index] = Answer::Whole;
            }
        }
    }

    /// Walks the columns of a table for every target. SNMPv1 has no getBulk, so a v1 target
    /// walks each column on its own.
    fn table(
        &self,
        columns: &[Vec<u32>],
        targets: &[(usize, SnmpTarget)],
        polled: &[Target],
        raw: &mut [RawValues],
        answers: &mut [Answer],
    ) {
        let columns: Vec<Oid> = columns.iter().cloned().map(Oid::new).collect();
        let (v1, bulk): (Vec<_>, Vec<_>) = targets
            .iter()
            .cloned()
            .partition(|(_, t)| matches!(t.credential.as_ref(), SnmpCredential::V1 { .. }));
        self.walk_each_column(&columns, &v1, raw, answers);
        self.walk_in_bulk(&columns, bulk, polled, raw, answers);
    }

    fn walk_each_column(
        &self,
        columns: &[Oid],
        targets: &[(usize, SnmpTarget)],
        raw: &mut [RawValues],
        answers: &mut [Answer],
    ) {
        if targets.is_empty() {
            return;
        }
        let (indices, snmp): (Vec<usize>, Vec<SnmpTarget>) = targets.iter().cloned().unzip();
        let mut failed = vec![false; indices.len()];
        let mut found: Vec<Vec<VarBind>> = vec![Vec::new(); indices.len()];
        for column in columns {
            let answers = self.port.query(&SnmpOperation::Walk(column.clone()), &snmp);
            for (i, answer) in answers.into_iter().enumerate() {
                match answer {
                    Ok(bindings) => found[i].extend(bindings),
                    Err(_) => failed[i] = true,
                }
            }
        }
        for (i, index) in indices.into_iter().enumerate() {
            if !failed[i] {
                raw[index] = raw_values(&found[i]);
                answers[index] = Answer::Whole;
            }
        }
    }

    /// The getBulk walk: each round asks every target the next rows of the columns it has not
    /// finished, one request for all of them, as long as a column returns rows below itself.
    fn walk_in_bulk(
        &self,
        columns: &[Oid],
        targets: Vec<(usize, SnmpTarget)>,
        polled: &[Target],
        raw: &mut [RawValues],
        answers: &mut [Answer],
    ) {
        let mut walks: Vec<Walk> = targets
            .into_iter()
            .map(|(index, target)| {
                let rows = self.max_repetitions(&polled[index]);
                Walk::new(index, target, columns, rows)
            })
            .collect();
        loop {
            // Targets at the same place of their walk, with the same rows per request, share a
            // request.
            let mut rounds: HashMap<(Vec<Oid>, u32), Vec<usize>> = HashMap::new();
            for (i, walk) in walks.iter().enumerate() {
                if !walk.failed && !walk.next.is_empty() {
                    let next = walk.next.iter().map(|(_, oid)| oid.clone()).collect();
                    rounds.entry((next, walk.rows)).or_default().push(i);
                }
            }
            if rounds.is_empty() {
                break;
            }
            for ((oids, rows), members) in rounds {
                let operation = SnmpOperation::GetBulk {
                    non_repeaters: 0,
                    max_repetitions: rows,
                    oids,
                };
                let snmp: Vec<SnmpTarget> =
                    members.iter().map(|&i| walks[i].target.clone()).collect();
                for (&i, answer) in members.iter().zip(self.port.query(&operation, &snmp)) {
                    match answer {
                        Ok(bindings) => walks[i].advance(columns, &bindings),
                        Err(_) => walks[i].failed = true,
                    }
                }
            }
        }
        for walk in walks {
            if !walk.failed {
                raw[walk.index] = raw_values(&walk.found);
                answers[walk.index] = if walk.cut {
                    Answer::Partial
                } else {
                    Answer::Whole
                };
            }
        }
    }
}

/// The getBulk walk of a table for one target.
struct Walk {
    index: usize,
    target: SnmpTarget,
    /// The columns not finished yet, by their position, with the object to continue after.
    next: Vec<(usize, Oid)>,
    found: Vec<VarBind>,
    /// The rows taken of each column, by its position, counted as they come, so that a round
    /// costs its answer, not every row found before.
    taken: Vec<usize>,
    failed: bool,
    /// Whether a column ended before its end: at its row limit, at a binding that does not
    /// advance, or with no binding in an answer; its rows are kept, but they are not the whole
    /// table.
    cut: bool,
    /// The rows one getBulk request asks for.
    rows: u32,
    /// The bindings looked at so far, which a test bounds.
    #[cfg(test)]
    examined: usize,
}

impl Walk {
    fn new(index: usize, target: SnmpTarget, columns: &[Oid], rows: u32) -> Self {
        Walk {
            index,
            target,
            next: columns.iter().cloned().enumerate().collect(),
            found: Vec::new(),
            taken: vec![0; columns.len()],
            failed: false,
            cut: false,
            rows,
            #[cfg(test)]
            examined: 0,
        }
    }

    /// Takes the rows of an answer: its bindings come row by row, one per asked column. A column
    /// ends at the first binding outside it or at the end of the MIB view; it is cut at a binding
    /// that does not advance, at its row limit, or where the answer holds no binding of it.
    fn advance(&mut self, columns: &[Oid], bindings: &[VarBind]) {
        let width = self.next.len();
        let mut next = Vec::new();
        for (slot, (position, after)) in self.next.iter().enumerate() {
            let column = &columns[*position];
            let mut last = after.clone();
            let mut open = true;
            for binding in bindings.iter().skip(slot).step_by(width) {
                #[cfg(test)]
                {
                    self.examined += 1;
                }
                let inside = binding.oid.starts_with(column) && binding.oid != *column;
                if !inside || binding.oid <= last || binding.value == SnmpValue::EndOfMibView {
                    self.cut |=
                        inside && binding.oid <= last && binding.value != SnmpValue::EndOfMibView;
                    open = false;
                    break;
                }
                last = binding.oid.clone();
                self.found.push(binding.clone());
                self.taken[*position] += 1;
            }
            if !open {
                continue;
            }
            if last != *after && self.taken[*position] < ROWS_PER_COLUMN {
                next.push((*position, last));
            } else {
                self.cut = true;
            }
        }
        self.next = next;
    }
}

impl PollCollector for SnmpPollCollector {
    /// A target answered whole where each get or walk of the request got its whole answer, in
    /// the default context and in each further context asked, a table without rows included. A
    /// timeout or an error of a get or a walk is no answer; a walk cut short is a partial one;
    /// the contexts' answers join ([`Answer::join`]). A target without a credential answered
    /// none.
    fn poll_answered(
        &self,
        request: &Request,
        targets: &[Target],
    ) -> io::Result<Vec<(RawValues, Answer)>> {
        let Request::Snmp(request) = request else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the SNMP collector polls SNMP requests only",
            ));
        };
        let mut raw = vec![RawValues::new(); targets.len()];
        let mut answers = vec![Answer::None; targets.len()];
        let known: Vec<(usize, SnmpTarget)> = targets
            .iter()
            .enumerate()
            .filter_map(|(i, t)| Some((i, self.snmp_target(t)?)))
            .collect();
        self.ask(request, &known, targets, &mut raw, &mut answers);
        Ok(raw.into_iter().zip(answers).collect())
    }

    fn stop(&self) {
        self.port.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use imedge_domain::RawValue;

    use super::*;
    use crate::snmp::{Secret, SnmpError, SnmpResult};

    /// An agent with one table of two columns and three rows, which records the requests.
    /// A target as the agent saw it: its address, its timeout, and the rows of a getBulk request.
    type Asked = (SocketAddr, Option<Duration>, Option<u32>);

    #[derive(Default)]
    struct Agent {
        asked: Mutex<Vec<SnmpOperation>>,
        /// Each target asked: its address, its timeout, and the rows of a getBulk request.
        by_target: Mutex<Vec<Asked>>,
    }

    fn oid(text: &str) -> Oid {
        text.parse().unwrap()
    }

    /// The raw values of each target of a poll, without what it answered.
    fn raw_of(answers: Vec<(RawValues, Answer)>) -> Vec<RawValues> {
        answers.into_iter().map(|(raw, _)| raw).collect()
    }

    const OBJECTS: &[(&str, u32)] = &[
        ("1.3.6.1.2.1.1.3.0", 42),
        ("1.3.6.1.2.1.2.2.1.10.1", 11),
        ("1.3.6.1.2.1.2.2.1.10.2", 12),
        ("1.3.6.1.2.1.2.2.1.10.3", 13),
        ("1.3.6.1.2.1.2.2.1.16.1", 21),
        ("1.3.6.1.2.1.2.2.1.16.2", 22),
        ("1.3.6.1.2.1.2.2.1.16.3", 23),
        ("1.3.6.1.2.1.4.1.0", 1),
    ];

    impl Agent {
        fn after(&self, oid: &Oid) -> VarBind {
            OBJECTS
                .iter()
                .map(|(o, v)| (self::oid(o), *v))
                .find(|(o, _)| o > oid)
                .map_or_else(
                    || VarBind {
                        oid: oid.clone(),
                        value: SnmpValue::EndOfMibView,
                    },
                    |(o, v)| VarBind {
                        oid: o,
                        value: SnmpValue::Counter32(v),
                    },
                )
        }

        fn answer(&self, operation: &SnmpOperation) -> SnmpResult {
            match operation {
                SnmpOperation::GetBulk {
                    max_repetitions,
                    oids,
                    ..
                } => {
                    let mut current = oids.clone();
                    let mut bindings = Vec::new();
                    for _ in 0..*max_repetitions {
                        for slot in &mut current {
                            let binding = self.after(slot);
                            *slot = binding.oid.clone();
                            bindings.push(binding);
                        }
                    }
                    Ok(bindings)
                }
                SnmpOperation::Get(oids) => Ok(oids
                    .iter()
                    .map(|o| VarBind {
                        oid: o.clone(),
                        value: OBJECTS
                            .iter()
                            .find(|(x, _)| oid(x) == *o)
                            .map_or(SnmpValue::NoSuchObject, |(_, v)| SnmpValue::Counter32(*v)),
                    })
                    .collect()),
                _ => unreachable!("the collector asks with get and getBulk"),
            }
        }
    }

    impl SnmpPort for Agent {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            self.asked.lock().unwrap().push(operation.clone());
            let rows = match operation {
                SnmpOperation::GetBulk {
                    max_repetitions, ..
                } => Some(*max_repetitions),
                _ => None,
            };
            self.by_target
                .lock()
                .unwrap()
                .extend(targets.iter().map(|t| (t.address, t.timeout, rows)));
            targets
                .iter()
                .map(|t| {
                    if t.address.port() == 9 {
                        Err(SnmpError::Timeout { target: t.address })
                    } else {
                        self.answer(operation)
                    }
                })
                .collect()
        }
        fn probe(&self, _: &[SocketAddr], _: &SnmpCredential) -> Vec<SnmpResult> {
            Vec::new()
        }
        fn stop(&self) {}
    }

    fn collector(agent: Arc<Agent>, targets: &[Target], max_repetitions: u32) -> SnmpPollCollector {
        let credential = Arc::new(SnmpCredential::V2c {
            community: Secret::new("public"),
        });
        let credentials = targets
            .iter()
            .map(|t| (*t, Arc::clone(&credential)))
            .collect();
        SnmpPollCollector::new(agent, credentials, max_repetitions)
    }

    fn numbers(raw: &RawValues) -> Vec<(String, i128)> {
        raw.iter()
            .map(|(name, value)| match value {
                RawValue::Integer(n) => (name.clone(), *n),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn a_table_is_walked_for_all_columns_in_one_bulk_request_per_round() {
        let agent = Arc::new(Agent::default());
        let targets: Vec<Target> = vec!["127.0.0.1:1161".parse().unwrap()];
        let collector = collector(Arc::clone(&agent), &targets, 2);
        let request = Request::Snmp(SnmpRequest::Table(vec![
            vec![1, 3, 6, 1, 2, 1, 2, 2, 1, 10],
            vec![1, 3, 6, 1, 2, 1, 2, 2, 1, 16],
        ]));
        let raw = collector
            .poll_answered(&request, &targets)
            .map(raw_of)
            .unwrap();
        let mut got = numbers(&raw[0]);
        got.sort();
        assert_eq!(
            got,
            [
                ("1.3.6.1.2.1.2.2.1.10.1".to_owned(), 11),
                ("1.3.6.1.2.1.2.2.1.10.2".to_owned(), 12),
                ("1.3.6.1.2.1.2.2.1.10.3".to_owned(), 13),
                ("1.3.6.1.2.1.2.2.1.16.1".to_owned(), 21),
                ("1.3.6.1.2.1.2.2.1.16.2".to_owned(), 22),
                ("1.3.6.1.2.1.2.2.1.16.3".to_owned(), 23),
            ]
        );
        // Two rows per request: the second round ends both columns.
        assert_eq!(agent.asked.lock().unwrap().len(), 2);
    }

    // Ticket 37: a table without rows is an answer, and tells the node that the target was
    // polled completely; a target that does not answer, or has no credential, gave none.
    #[test]
    fn a_table_without_rows_is_an_answer_and_a_timeout_is_none() {
        let agent = Arc::new(Agent::default());
        let silent: Target = "127.0.0.1:9".parse().unwrap();
        let unknown: Target = "127.0.0.2:161".parse().unwrap();
        let known: Target = "127.0.0.1:1161".parse().unwrap();
        let collector = collector(agent, &[silent, known], 10);
        let empty = Request::Snmp(SnmpRequest::Table(vec![vec![
            1, 3, 6, 1, 2, 1, 2, 2, 1, 20,
        ]]));
        let answers = collector
            .poll_answered(&empty, &[silent, unknown, known])
            .unwrap();
        assert_eq!(
            answers,
            [
                (RawValues::new(), Answer::None),
                (RawValues::new(), Answer::None),
                (RawValues::new(), Answer::Whole)
            ]
        );
        let get = Request::Snmp(SnmpRequest::Get(vec![vec![1, 3, 6, 1, 2, 1, 1, 3, 0]]));
        let answers: Vec<Answer> = collector
            .poll_answered(&get, &[silent, known])
            .unwrap()
            .into_iter()
            .map(|(_, answer)| answer)
            .collect();
        assert_eq!(answers, [Answer::None, Answer::Whole]);
    }

    #[test]
    fn a_target_that_does_not_answer_or_has_no_credential_yields_no_values() {
        let agent = Arc::new(Agent::default());
        let silent: Target = "127.0.0.1:9".parse().unwrap();
        let unknown: Target = "127.0.0.2:161".parse().unwrap();
        let known: Target = "127.0.0.1:1161".parse().unwrap();
        let collector = collector(agent, &[silent, known], 10);
        let request = Request::Snmp(SnmpRequest::Get(vec![vec![1, 3, 6, 1, 2, 1, 1, 3, 0]]));
        let raw = collector
            .poll_answered(&request, &[silent, unknown, known])
            .map(raw_of)
            .unwrap();
        assert!(raw[0].is_empty());
        assert!(raw[1].is_empty());
        assert_eq!(numbers(&raw[2]), [("1.3.6.1.2.1.1.3.0".to_owned(), 42)]);
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn the_quirks_of_a_profile_apply_to_its_target_only() {
        let agent = Arc::new(Agent::default());
        let slow: Target = "127.0.0.1:1161".parse().unwrap();
        let usual: Target = "127.0.0.2:1161".parse().unwrap();
        let generous: Target = "127.0.0.3:1161".parse().unwrap();
        let quirks = Quirks {
            max_repetitions: Some(1),
            timeout: Some(Duration::from_secs(10)),
            ..Quirks::default()
        };
        // A limit above the collector's rows caps nothing.
        let above = Quirks {
            max_repetitions: Some(100),
            ..Quirks::default()
        };
        let collector = collector(Arc::clone(&agent), &[slow, usual, generous], 25)
            .with_quirks(HashMap::from([(slow, quirks), (generous, above)]));
        let request = Request::Snmp(SnmpRequest::Table(vec![vec![
            1, 3, 6, 1, 2, 1, 2, 2, 1, 10,
        ]]));
        let raw = collector
            .poll_answered(&request, &[slow, usual, generous])
            .map(raw_of)
            .unwrap();
        // Both walk the whole column, each with requests of its own size.
        assert_eq!(raw[0].len(), 3);
        assert_eq!(raw[1].len(), 3);
        let asked = agent.by_target.lock().unwrap().clone();
        let of = |target: Target| -> Vec<(Option<Duration>, Option<u32>)> {
            asked
                .iter()
                .filter(|(address, _, _)| address.ip() == target.address)
                .map(|(_, timeout, rows)| (*timeout, *rows))
                .collect()
        };
        // One row per request: three rows and the request that finds the column's end.
        assert_eq!(of(slow), vec![(Some(Duration::from_secs(10)), Some(1)); 4]);
        assert_eq!(of(usual), [(None, Some(25))]);
        assert_eq!(of(generous), [(None, Some(25))]);
    }

    // Ticket 34: Datadog's profile hp-ilo says, after HPE, that an iLO 5 answers getBulk
    // requests of at most 5 rows; whatever rows the node asks of other targets, an iLO is asked
    // no more.
    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn an_ilo_is_asked_no_more_than_5_rows_at_once() {
        let agent = Arc::new(Agent::default());
        let ilo: Target = "127.0.0.1:1161".parse().unwrap();
        let quirks = imedge_domain::Profiles::embedded()
            .get("hpe-ilo")
            .unwrap()
            .quirks
            .clone();
        for rows in [25, 1000] {
            agent.by_target.lock().unwrap().clear();
            let collector = collector(Arc::clone(&agent), &[ilo], rows)
                .with_quirks(HashMap::from([(ilo, quirks.clone())]));
            let request = Request::Snmp(SnmpRequest::Table(vec![
                vec![1, 3, 6, 1, 2, 1, 2, 2, 1, 10],
                vec![1, 3, 6, 1, 2, 1, 2, 2, 1, 16],
            ]));
            let raw = collector
                .poll_answered(&request, &[ilo])
                .map(raw_of)
                .unwrap();
            assert_eq!(raw[0].len(), 6);
            let asked = agent.by_target.lock().unwrap().clone();
            assert!(!asked.is_empty());
            assert!(
                asked
                    .iter()
                    .all(|(_, _, rows)| rows.is_some_and(|r| r <= 5)),
                "{asked:?}"
            );
        }
    }

    /// A Cisco router that serves the tables of each VRF in an SNMP context of its own: the
    /// default context maps the contexts to VRFs and holds a peer of the global table, each
    /// context of a VRF holds a peer of that VRF, all with the same address.
    struct Router {
        /// The communities or SNMPv3 context names each request named.
        named: Mutex<Vec<String>>,
        /// The context that does not answer, if any.
        silent: Mutex<Option<String>>,
        /// Whether the default context holds a second peer of the global table.
        second: bool,
        /// Whether a walk does not advance past the first row of a column, so that it is cut.
        stuck: Mutex<bool>,
    }

    const STATE: &str = "1.3.6.1.2.1.15.3.1.2";
    const REMOTE_AS: &str = "1.3.6.1.2.1.15.3.1.9";
    const CONTEXT_VRF: &str = "1.3.6.1.4.1.9.9.468.1.1.1.2";

    impl Router {
        /// The objects of the context a credential names, in order.
        fn objects(context: &str) -> Vec<(Oid, SnmpValue)> {
            let peer = |asn: u32| {
                vec![
                    (oid(&format!("{STATE}.198.51.100.1")), SnmpValue::Integer(6)),
                    (
                        oid(&format!("{REMOTE_AS}.198.51.100.1")),
                        SnmpValue::Integer(i32::try_from(asn).unwrap()),
                    ),
                ]
            };
            let named = |name: &str, vrf: &str| {
                let index: Vec<String> = std::iter::once(name.len().to_string())
                    .chain(name.bytes().map(|b| b.to_string()))
                    .collect();
                (
                    oid(&format!("{CONTEXT_VRF}.{}", index.join("."))),
                    SnmpValue::OctetString(vrf.as_bytes().to_vec()),
                )
            };
            let mut objects = match context {
                "" => {
                    let mut o = peer(64500);
                    o.extend([named("vrf-red", "RED"), named("vrf-blue", "BLUE")]);
                    o
                }
                "vrf-red" => peer(64501),
                "vrf-blue" => peer(65551),
                _ => Vec::new(),
            };
            objects.sort_by(|a, b| a.0.cmp(&b.0));
            objects
        }

        fn context_of(credential: &SnmpCredential) -> String {
            match credential {
                SnmpCredential::V3 { context, .. } => context.clone(),
                SnmpCredential::V1 { community } | SnmpCredential::V2c { community } => community
                    .expose()
                    .strip_prefix("public")
                    .and_then(|rest| rest.strip_prefix('@'))
                    .unwrap_or_default()
                    .to_owned(),
            }
        }
    }

    impl SnmpPort for Router {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            targets
                .iter()
                .map(|t| {
                    let name = match t.credential.as_ref() {
                        SnmpCredential::V3 { context, .. } => context.clone(),
                        SnmpCredential::V1 { community } | SnmpCredential::V2c { community } => {
                            community.expose().to_owned()
                        }
                    };
                    self.named.lock().unwrap().push(name);
                    let context = Router::context_of(&t.credential);
                    if self.silent.lock().unwrap().as_deref() == Some(context.as_str()) {
                        return Err(SnmpError::Timeout { target: t.address });
                    }
                    let mut objects = Router::objects(&context);
                    if self.second && context.is_empty() {
                        objects.extend([
                            (oid(&format!("{STATE}.198.51.100.2")), SnmpValue::Integer(6)),
                            (
                                oid(&format!("{REMOTE_AS}.198.51.100.2")),
                                SnmpValue::Integer(64502),
                            ),
                        ]);
                        objects.sort_by(|a, b| a.0.cmp(&b.0));
                    }
                    let stuck = *self.stuck.lock().unwrap();
                    let after = |from: &Oid| {
                        if stuck && objects.iter().any(|(o, _)| o == from) {
                            // The row asked after comes again: the walk does not advance.
                            return VarBind {
                                oid: from.clone(),
                                value: SnmpValue::Integer(6),
                            };
                        }
                        objects.iter().find(|(o, _)| o > from).map_or_else(
                            || VarBind {
                                oid: from.clone(),
                                value: SnmpValue::EndOfMibView,
                            },
                            |(o, v)| VarBind {
                                oid: o.clone(),
                                value: v.clone(),
                            },
                        )
                    };
                    let SnmpOperation::GetBulk {
                        max_repetitions,
                        oids,
                        ..
                    } = operation
                    else {
                        unreachable!("the collector walks the tables of v2c and v3 with getBulk")
                    };
                    let mut current = oids.clone();
                    let mut bindings = Vec::new();
                    for _ in 0..*max_repetitions {
                        for slot in &mut current {
                            let binding = after(slot);
                            *slot = binding.oid.clone();
                            bindings.push(binding);
                        }
                    }
                    Ok(bindings)
                })
                .collect()
        }
        fn probe(&self, _: &[SocketAddr], _: &SnmpCredential) -> Vec<SnmpResult> {
            Vec::new()
        }
        fn stop(&self) {}
    }

    /// The bgp_peer records of the router as the collector reads them in every context, after
    /// it read the contexts from cContextMappingTable.
    fn peers_in_contexts(credential: SnmpCredential, quirks: Quirks) -> (Vec<String>, Vec<String>) {
        use imedge_domain::Scenario;
        let router: Target = "192.0.2.10:161".parse().unwrap();
        let port = Arc::new(Router {
            named: Mutex::new(Vec::new()),
            silent: Mutex::new(None),
            second: false,
            stuck: Mutex::new(false),
        });
        let credentials = HashMap::from([(router, Arc::new(credential))]);
        let quirks = HashMap::from([(router, quirks)]);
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
        let collector =
            SnmpPollCollector::new(Arc::clone(&port) as Arc<dyn SnmpPort>, credentials, 10)
                .with_quirks(quirks)
                .with_contexts(HashMap::from([(router, contexts)]));
        let peers = Scenario::defined("bgp-peers").unwrap();
        let raw = collector
            .poll_answered(&peers.source.request, &[router])
            .map(raw_of)
            .unwrap();
        let records = peers
            .records(&raw[0])
            .iter()
            .map(|r| {
                format!(
                    "{}/{} as {}",
                    r.get("routing_instance").unwrap(),
                    r.get("remote_address").unwrap(),
                    r.get("remote_as").unwrap()
                )
            })
            .collect();
        let mut named = port.named.lock().unwrap().clone();
        named.dedup();
        (records, named)
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn a_request_in_contexts_reads_each_context_and_maps_its_rows_to_its_vrf() {
        let v3 = SnmpCredential::v3("monitor", crate::snmp::Security::NoAuthNoPriv).unwrap();
        let (records, named) = peers_in_contexts(v3, Quirks::default());
        // One peer address in three routing tables: the global one, BLUE, and RED, the contexts
        // in the order of their names.
        assert_eq!(
            records,
            [
                "default/198.51.100.1 as 64500",
                "BLUE/198.51.100.1 as 65551",
                "RED/198.51.100.1 as 64501",
            ]
        );
        assert_eq!(named, ["", "vrf-blue", "vrf-red"]);
    }

    // The review of ticket 37: a target answered a request in contexts only where every context
    // answered; a context that times out keeps the records the node adopted unconfirmed for it,
    // such as the PHP node's BGP peers of that VRF. The design revision of 2026-11-26, ticket
    // 01: of the two contexts besides the default one, one times out, so the target's answer is
    // partial.
    // Verifies: DAT-embedded-store-replaces-redis, OPS-edges-switch-one-by-one
    #[test]
    fn a_context_that_does_not_answer_keeps_the_unconfirmed_records_of_the_target() {
        use crate::ports::StateStore;
        use imedge_domain::{EventState, RecordUpdate, Scenario};

        let router: Target = "192.0.2.10:161".parse().unwrap();
        let port = Arc::new(Router {
            named: Mutex::new(Vec::new()),
            silent: Mutex::new(None),
            second: false,
            stuck: Mutex::new(false),
        });
        let v3 = SnmpCredential::v3("monitor", crate::snmp::Security::NoAuthNoPriv).unwrap();
        let credentials = HashMap::from([(router, Arc::new(v3))]);
        let mapping = Scenario::defined("cisco-context-mapping").unwrap();
        let raw = SnmpPollCollector::new(
            Arc::clone(&port) as Arc<dyn SnmpPort>,
            credentials.clone(),
            10,
        )
        .poll_answered(&mapping.source.request, &[router])
        .map(raw_of)
        .unwrap();
        let contexts = SnmpContext::named_by(&mapping.records(&raw[0]));
        let collector =
            SnmpPollCollector::new(Arc::clone(&port) as Arc<dyn SnmpPort>, credentials, 10)
                .with_contexts(HashMap::from([(router, contexts)]));
        let mut peers = Scenario::defined("bgp-peers").unwrap();
        peers.source.targets = vec![router];

        let whole = collector
            .poll_answered(&peers.source.request, &[router])
            .unwrap();
        assert_eq!(whole[0].1, Answer::Whole, "every context answered");
        let red = peers
            .records(&whole[0].0)
            .into_iter()
            .find(|r| {
                r.get("routing_instance")
                    .map(ToString::to_string)
                    .as_deref()
                    == Some("RED")
            })
            .unwrap();
        *port.silent.lock().unwrap() = Some("vrf-red".into());
        let partial = collector
            .poll_answered(&peers.source.request, &[router])
            .unwrap();
        assert_eq!(
            partial[0].1,
            Answer::Partial,
            "the context vrf-red timed out"
        );
        assert!(
            !partial[0].0.is_empty(),
            "the other contexts' rows are kept"
        );

        let store = Arc::new(crate::inventory::tests::MemoryStore::default());
        let inventory = crate::Inventory::new(store.clone(), HashMap::new());
        store
            .adopt_unconfirmed(&RecordUpdate {
                target: inventory.uuid(&router),
                scenario: peers.uuid,
                records: vec![red.clone()],
                complete: Vec::new(),
                removed: Vec::new(),
            })
            .unwrap();
        inventory.expect_polls(HashMap::from([(
            router,
            std::collections::HashSet::from([peers.uuid]),
        )]));
        crate::collect::poll_targets(
            &peers,
            &[router],
            &collector,
            &crate::MetricQueue::new(10),
            &NoEvents,
            &Mutex::new(EventState::default()),
            Some(&inventory),
        )
        .unwrap();
        let stream = store.stream.lock().unwrap();
        assert!(
            stream
                .iter()
                .all(|c| c.action != imedge_domain::ChangeAction::Delete),
            "{stream:?}"
        );
    }

    /// The router's BGP peers polled once through `poll_targets` into `inventory`, as the node
    /// polls them; returns the changes the poll wrote to the change stream.
    fn poll_peers(
        collector: &SnmpPollCollector,
        router: Target,
        inventory: &crate::Inventory,
        store: &crate::inventory::tests::MemoryStore,
    ) -> Vec<imedge_domain::Change> {
        let mut peers = imedge_domain::Scenario::defined("bgp-peers").unwrap();
        peers.source.targets = vec![router];
        let before = store.stream.lock().unwrap().len();
        crate::collect::poll_targets(
            &peers,
            &[router],
            collector,
            &crate::MetricQueue::new(10),
            &NoEvents,
            &Mutex::new(imedge_domain::EventState::default()),
            Some(inventory),
        )
        .unwrap();
        store.stream.lock().unwrap()[before..].to_vec()
    }

    // The review of ticket 01 of the design revision of 2026-11-26: a partial answer deletes
    // no record a whole poll confirmed. The RED peer, created by a whole poll, stays when the
    // context vrf-red times out, and the change stream carries nothing of it, so the hub keeps
    // its row rather than deleting it and creating it again at the next whole poll.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_confirmed_record_of_a_context_that_times_out_is_kept() {
        use imedge_domain::Scenario;
        let router: Target = "192.0.2.10:161".parse().unwrap();
        let port = Arc::new(Router {
            named: Mutex::new(Vec::new()),
            silent: Mutex::new(None),
            second: false,
            stuck: Mutex::new(false),
        });
        let v3 = SnmpCredential::v3("monitor", crate::snmp::Security::NoAuthNoPriv).unwrap();
        let credentials = HashMap::from([(router, Arc::new(v3))]);
        let mapping = Scenario::defined("cisco-context-mapping").unwrap();
        let raw = SnmpPollCollector::new(
            Arc::clone(&port) as Arc<dyn SnmpPort>,
            credentials.clone(),
            10,
        )
        .poll_answered(&mapping.source.request, &[router])
        .map(raw_of)
        .unwrap();
        let contexts = SnmpContext::named_by(&mapping.records(&raw[0]));
        let collector =
            SnmpPollCollector::new(Arc::clone(&port) as Arc<dyn SnmpPort>, credentials, 10)
                .with_contexts(HashMap::from([(router, contexts)]));
        let store = Arc::new(crate::inventory::tests::MemoryStore::default());
        let inventory = crate::Inventory::new(store.clone(), HashMap::new());

        let created = poll_peers(&collector, router, &inventory, &store);
        assert_eq!(created.len(), 3, "the global, BLUE, and RED peers");
        *port.silent.lock().unwrap() = Some("vrf-red".into());
        let partial = poll_peers(&collector, router, &inventory, &store);
        assert!(partial.is_empty(), "{partial:?}");
        *port.silent.lock().unwrap() = None;
        let whole = poll_peers(&collector, router, &inventory, &store);
        assert!(whole.is_empty(), "no create again: {whole:?}");
    }

    // The review of ticket 01 of the design revision of 2026-11-26: a walk cut short keeps the
    // records a whole poll confirmed behind the cut, and the change stream carries nothing of
    // them.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_confirmed_record_behind_a_cut_walk_is_kept() {
        let router: Target = "192.0.2.10:161".parse().unwrap();
        let port = Arc::new(Router {
            named: Mutex::new(Vec::new()),
            silent: Mutex::new(None),
            second: true,
            stuck: Mutex::new(false),
        });
        let v3 = SnmpCredential::v3("monitor", crate::snmp::Security::NoAuthNoPriv).unwrap();
        let collector = SnmpPollCollector::new(
            Arc::clone(&port) as Arc<dyn SnmpPort>,
            HashMap::from([(router, Arc::new(v3))]),
            1,
        );
        let store = Arc::new(crate::inventory::tests::MemoryStore::default());
        let inventory = crate::Inventory::new(store.clone(), HashMap::new());

        let created = poll_peers(&collector, router, &inventory, &store);
        assert_eq!(created.len(), 2, "two peers of the global table");
        *port.stuck.lock().unwrap() = true;
        let cut = poll_peers(&collector, router, &inventory, &store);
        assert!(cut.is_empty(), "{cut:?}");
        *port.stuck.lock().unwrap() = false;
        let whole = poll_peers(&collector, router, &inventory, &store);
        assert!(whole.is_empty(), "no create again: {whole:?}");
    }

    /// An event sink that drops what it gets.
    struct NoEvents;

    impl crate::ports::EventSink for NoEvents {
        fn emit(&self, _: &imedge_domain::Event) {}
        fn poll_failed(&self, scenario: &str, error: &io::Error) {
            panic!("{scenario}: {error}");
        }
    }

    /// An agent whose getBulk answers return each column's first row again and again, as an agent
    /// that does not advance, or nothing at all.
    struct Stuck {
        empty: bool,
    }

    impl SnmpPort for Stuck {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            let SnmpOperation::GetBulk { oids, .. } = operation else {
                unreachable!()
            };
            let binding = |column: &Oid| VarBind {
                oid: oid(&format!("{column}.1")),
                value: SnmpValue::Integer(1),
            };
            targets
                .iter()
                .map(|_| {
                    Ok(if self.empty {
                        Vec::new()
                    } else {
                        oids.iter().chain(oids).map(binding).collect()
                    })
                })
                .collect()
        }
        fn probe(&self, _: &[SocketAddr], _: &SnmpCredential) -> Vec<SnmpResult> {
            Vec::new()
        }
        fn stop(&self) {}
    }

    // The review of ticket 37: a walk cut short, by a binding that does not advance or by an
    // answer without a binding of a column, keeps its rows but is no whole answer. The design
    // revision of 2026-11-26, ticket 01: it is a partial answer, the empty one included, since
    // the agent answered.
    #[test]
    fn a_walk_cut_short_is_no_whole_answer() {
        let target: Target = "127.0.0.1:1161".parse().unwrap();
        let credential = Arc::new(SnmpCredential::V2c {
            community: Secret::new("public"),
        });
        let table = Request::Snmp(SnmpRequest::Table(vec![vec![1, 3, 6, 1, 2, 1, 2, 2, 1, 8]]));
        for empty in [false, true] {
            let collector = SnmpPollCollector::new(
                Arc::new(Stuck { empty }),
                HashMap::from([(target, Arc::clone(&credential))]),
                10,
            );
            let answers = collector.poll_answered(&table, &[target]).unwrap();
            assert_eq!(answers[0].1, Answer::Partial, "empty answer: {empty}");
            assert_eq!(answers[0].0.is_empty(), empty);
        }
    }

    /// An agent whose table column has no end: each getBulk answers the rows after the one asked.
    struct Endless;

    impl SnmpPort for Endless {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            let SnmpOperation::GetBulk {
                oids,
                max_repetitions,
                ..
            } = operation
            else {
                unreachable!()
            };
            let after = oids[0].arcs().last().copied().unwrap_or_default();
            let column = &oids[0].arcs()[..10];
            let bindings: Vec<VarBind> = (1..=*max_repetitions)
                .map(|row| VarBind {
                    oid: Oid::new([column, &[after + row]].concat()),
                    value: SnmpValue::Integer(1),
                })
                .collect();
            targets.iter().map(|_| Ok(bindings.clone())).collect()
        }
        fn probe(&self, _: &[SocketAddr], _: &SnmpCredential) -> Vec<SnmpResult> {
            Vec::new()
        }
        fn stop(&self) {}
    }

    // The design revision of 2026-11-26, ticket 01: a walk cut by the row limit keeps the rows
    // up to the limit, and its answer is partial.
    #[test]
    fn a_walk_cut_by_the_row_limit_is_a_partial_answer() {
        let target: Target = "127.0.0.1:1161".parse().unwrap();
        let collector = SnmpPollCollector::new(
            Arc::new(Endless),
            HashMap::from([(
                target,
                Arc::new(SnmpCredential::V2c {
                    community: Secret::new("public"),
                }),
            )]),
            1000,
        );
        let table = Request::Snmp(SnmpRequest::Table(vec![vec![1, 3, 6, 1, 2, 1, 2, 2, 1, 8]]));
        let answers = collector.poll_answered(&table, &[target]).unwrap();
        assert_eq!(answers[0].1, Answer::Partial);
        assert_eq!(answers[0].0.len(), ROWS_PER_COLUMN);
    }

    /// The answer of a getBulk request for `rows` rows after each column's object in `next`, from
    /// a table of `width` columns and `height` rows, row by row.
    fn rows_after(next: &[(usize, Oid)], columns: &[Oid], rows: u32, height: u32) -> Vec<VarBind> {
        let mut answer = Vec::new();
        for step in 1..=rows {
            for (position, after) in next {
                let column = &columns[*position];
                let row = if after == column {
                    step
                } else {
                    after.arcs().last().unwrap() + step
                };
                answer.push(if row <= height {
                    VarBind {
                        oid: Oid::new([column.arcs(), &[row]].concat()),
                        value: SnmpValue::Integer(1),
                    }
                } else {
                    VarBind {
                        oid: oid("1.3.6.1.2.1.4.1.0"),
                        value: SnmpValue::Integer(1),
                    }
                });
            }
        }
        answer
    }

    // The branch review of 2026-11-27: a walk looks at each binding of an answer a bounded number
    // of times, so its work grows with the rows it takes, not with the rows times its rounds.
    #[test]
    fn a_walk_looks_at_each_binding_a_bounded_number_of_times() {
        let columns: Vec<Oid> = (1..=5)
            .map(|c| Oid::new(vec![1, 3, 6, 1, 2, 1, 2, 2, 1, c]))
            .collect();
        let (rows, height) = (10, 2_000);
        let target = SnmpTarget {
            address: "127.0.0.1:1161".parse().unwrap(),
            credential: Arc::new(SnmpCredential::V2c {
                community: Secret::new("public"),
            }),
            timeout: None,
        };
        let mut walk = Walk::new(0, target, &columns, rows);
        let mut answered = 0;
        while !walk.next.is_empty() {
            let answer = rows_after(&walk.next, &columns, rows, height);
            answered += answer.len();
            walk.advance(&columns, &answer);
        }
        assert!(!walk.cut && !walk.failed);
        assert_eq!(walk.found.len(), 5 * height as usize);
        assert!(
            walk.examined <= answered,
            "looked at {} bindings of {answered} answered",
            walk.examined
        );
    }

    /// A FortiGate with the VDOMs root and LAB, each with a BGP peer of its own: FortiOS takes
    /// the VDOM from a suffix of the SNMPv3 user name or of the community, and answers a request
    /// that names a context name with nothing (ticket 34).
    struct Fortigate {
        /// The SNMPv3 user and context name, or the community, of each request.
        named: Mutex<Vec<String>>,
    }

    const VDOM_NAME: &str = "1.3.6.1.4.1.12356.101.3.2.1.1.2";

    impl Fortigate {
        fn vdom(credential: &SnmpCredential) -> Option<String> {
            let (base, name) = match credential {
                SnmpCredential::V3 { user, context, .. } if context.is_empty() => ("monitor", user),
                SnmpCredential::V3 { .. } => return None,
                SnmpCredential::V1 { community } | SnmpCredential::V2c { community } => {
                    ("public", &community.expose().to_owned())
                }
            };
            let rest = name.strip_prefix(base)?;
            Some(match rest.strip_prefix('-') {
                Some(vdom) => vdom.to_owned(),
                None if rest.is_empty() => "root".to_owned(),
                None => return None,
            })
        }

        fn objects(vdom: Option<&str>) -> Vec<(Oid, SnmpValue)> {
            let peer = |address: &str, asn: i32| {
                vec![
                    (oid(&format!("{STATE}.{address}")), SnmpValue::Integer(6)),
                    (
                        oid(&format!("{REMOTE_AS}.{address}")),
                        SnmpValue::Integer(asn),
                    ),
                ]
            };
            let mut objects = match vdom {
                Some("root") => {
                    let mut o = peer("198.51.100.1", 64500);
                    o.extend([
                        (
                            oid(&format!("{VDOM_NAME}.1")),
                            SnmpValue::OctetString(b"root".to_vec()),
                        ),
                        (
                            oid(&format!("{VDOM_NAME}.2")),
                            SnmpValue::OctetString(b"LAB".to_vec()),
                        ),
                    ]);
                    o
                }
                Some("LAB") => peer("198.51.100.2", 64501),
                _ => Vec::new(),
            };
            objects.sort_by(|a, b| a.0.cmp(&b.0));
            objects
        }
    }

    impl SnmpPort for Fortigate {
        fn query(&self, operation: &SnmpOperation, targets: &[SnmpTarget]) -> Vec<SnmpResult> {
            targets
                .iter()
                .map(|t| {
                    self.named
                        .lock()
                        .unwrap()
                        .push(match t.credential.as_ref() {
                            SnmpCredential::V3 { user, context, .. } => format!("{user}/{context}"),
                            SnmpCredential::V1 { community }
                            | SnmpCredential::V2c { community } => community.expose().to_owned(),
                        });
                    let objects = Fortigate::objects(Fortigate::vdom(&t.credential).as_deref());
                    let SnmpOperation::GetBulk {
                        max_repetitions,
                        oids,
                        ..
                    } = operation
                    else {
                        unreachable!("the collector walks the tables of v2c and v3 with getBulk")
                    };
                    let mut current = oids.clone();
                    let mut bindings = Vec::new();
                    for _ in 0..*max_repetitions {
                        for slot in &mut current {
                            let binding = objects.iter().find(|(o, _)| o > slot).map_or_else(
                                || VarBind {
                                    oid: slot.clone(),
                                    value: SnmpValue::EndOfMibView,
                                },
                                |(o, v)| VarBind {
                                    oid: o.clone(),
                                    value: v.clone(),
                                },
                            );
                            *slot = binding.oid.clone();
                            bindings.push(binding);
                        }
                    }
                    Ok(bindings)
                })
                .collect()
        }
        fn probe(&self, _: &[SocketAddr], _: &SnmpCredential) -> Vec<SnmpResult> {
            Vec::new()
        }
        fn stop(&self) {}
    }

    /// The bgp_peer records of the FortiGate in every VDOM, the VDOMs read from fgVdTable, with
    /// the quirks of the profile fortinet-fortios, and what each request named.
    fn peers_in_vdoms(credential: SnmpCredential) -> (Vec<String>, Vec<String>) {
        use imedge_domain::Scenario;
        let fortigate: Target = "192.0.2.20:161".parse().unwrap();
        let port = Arc::new(Fortigate {
            named: Mutex::new(Vec::new()),
        });
        let profile = imedge_domain::Profiles::embedded()
            .get("fortinet-fortios")
            .unwrap();
        let credentials = HashMap::from([(fortigate, Arc::new(credential))]);
        let quirks = HashMap::from([(fortigate, profile.quirks.clone())]);
        let collector = SnmpPollCollector::new(
            Arc::clone(&port) as Arc<dyn SnmpPort>,
            credentials.clone(),
            10,
        )
        .with_quirks(quirks.clone());
        let vdoms = Scenario::defined("fortigate-vdoms").unwrap();
        let raw = collector
            .poll_answered(&vdoms.source.request, &[fortigate])
            .map(raw_of)
            .unwrap();
        let contexts = SnmpContext::named_by(&vdoms.records(&raw[0]));
        port.named.lock().unwrap().clear();
        let collector =
            SnmpPollCollector::new(Arc::clone(&port) as Arc<dyn SnmpPort>, credentials, 10)
                .with_quirks(quirks)
                .with_contexts(HashMap::from([(fortigate, contexts)]));
        let peers = Scenario::defined("bgp-peers").unwrap();
        let raw = collector
            .poll_answered(&peers.source.request, &[fortigate])
            .map(raw_of)
            .unwrap();
        let records = peers
            .records(&raw[0])
            .iter()
            .map(|r| {
                format!(
                    "{}/{} as {}",
                    r.get("routing_instance").unwrap(),
                    r.get("remote_address").unwrap(),
                    r.get("remote_as").unwrap()
                )
            })
            .collect();
        let mut named = port.named.lock().unwrap().clone();
        named.dedup();
        (records, named)
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn a_fortigate_is_asked_each_vdom_by_the_user_over_snmpv3_and_by_the_community_over_v2c() {
        let v3 = SnmpCredential::v3("monitor", crate::snmp::Security::NoAuthNoPriv).unwrap();
        let (records, named) = peers_in_vdoms(v3);
        // The default VDOM root answers the plain user as well as monitor-root.
        assert_eq!(
            records,
            [
                "default/198.51.100.1 as 64500",
                "LAB/198.51.100.2 as 64501",
                "root/198.51.100.1 as 64500",
            ]
        );
        assert_eq!(named, ["monitor/", "monitor-LAB/", "monitor-root/"]);
        let v2c = SnmpCredential::V2c {
            community: Secret::new("public"),
        };
        let (records, named) = peers_in_vdoms(v2c);
        assert_eq!(
            records,
            [
                "default/198.51.100.1 as 64500",
                "LAB/198.51.100.2 as 64501",
                "root/198.51.100.1 as 64500",
            ]
        );
        assert_eq!(named, ["public", "public-LAB", "public-root"]);
    }

    // Verifies: ARC-protocol-neutral-scenarios
    #[test]
    fn an_snmpv2c_target_reads_its_default_context_alone_even_where_its_profile_has_a_rule() {
        let v2c = || SnmpCredential::V2c {
            community: Secret::new("public"),
        };
        let quirks = imedge_domain::Profiles::embedded()
            .get("cisco-ios-xe")
            .unwrap()
            .quirks
            .clone();
        assert!(
            quirks.context.is_some(),
            "the profile keeps its rule as data"
        );
        for quirks in [quirks, Quirks::default()] {
            let (records, named) = peers_in_contexts(v2c(), quirks);
            assert_eq!(records, ["default/198.51.100.1 as 64500"]);
            assert_eq!(named, ["public"]);
        }
    }
}
