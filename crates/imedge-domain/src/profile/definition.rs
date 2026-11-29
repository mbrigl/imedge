//! Device profiles as data: the TOML files under `profiles/` of the repository, read and checked
//! here. The build script of the crate includes this file to refuse a profile with an error
//! before anything compiles, and checks there that the scenarios a profile names exist; the crate
//! includes it to read the same profiles at run time. So it uses no other module of the crate.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;

/// The profile of the targets that no other profile matches.
pub const GENERIC: &str = "generic";

/// One device profile: which targets it matches, which scenarios run on them, and their quirks.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileDef {
    /// The name, the same as the file's name without `.toml`.
    pub name: String,
    /// Of two profiles that match a target equally well, the one of the higher priority wins.
    #[serde(default)]
    pub priority: i32,
    /// The scenarios that run on every target of the profile.
    #[serde(default)]
    pub scenarios: Vec<String>,
    /// Lists of vendor variants of a scenario: of each list, the first variant whose probe the
    /// target answers runs on it. A list of one runs its scenario where the target answers its
    /// probe.
    #[serde(default)]
    pub variants: Vec<Vec<String>>,
    /// What a real device of the family has to confirm, where the profile rests on a guess.
    #[serde(default)]
    pub device_checks: Vec<String>,
    /// The recorded walks of real devices that confirm the profile.
    #[serde(default)]
    pub confirmed_by: Vec<String>,
    /// What public sources say to the device checks until a walk of a real device answers them.
    #[serde(default, rename = "provisional_answer")]
    pub provisional_answers: Vec<ProvisionalAnswer>,
    /// The rules that match a target; the profile matches when one of them does.
    #[serde(default, rename = "match")]
    pub rules: Vec<RuleDef>,
    #[serde(default)]
    pub quirks: QuirksDef,
}

/// The provisional answer to one device check, from a public source: a vendor's MIB or
/// documentation, or a public walk. A walk of a real device confirms or corrects it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvisionalAnswer {
    /// The device check it answers, by its number in `device_checks`, from 1.
    pub check: usize,
    /// What the source says, or that no public source answers the check.
    pub answer: String,
    /// The source: a URL or a document and its section; for no answer, what was searched.
    pub source: String,
}

/// A rule that matches a target by its sysObjectID and its sysDescr.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleDef {
    /// Prefixes of the sysObjectID, as dotted object identifiers; one of them must match.
    #[serde(default)]
    pub sys_object_id: Vec<String>,
    /// Patterns of the sysDescr, where `*` stands for any text; one of them must match.
    #[serde(default)]
    pub sys_descr: Vec<String>,
}

/// How a node talks to the targets of a profile, where they differ from the defaults.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuirksDef {
    /// The most rows one getBulk request of a table walk asks for.
    pub max_repetitions: Option<u32>,
    /// Seconds one request waits for its answer.
    pub timeout: Option<f64>,
    /// How an SNMPv1 or SNMPv2c request names an SNMP context: the community it sends, written
    /// with `{community}` and `{context}`, such as `{community}@{context}`. An SNMPv3 request
    /// names the context in its context name, unless `context_user` says otherwise.
    pub context: Option<String>,
    /// Whether a node asks the SNMP contexts of a target over SNMPv1 and SNMPv2c too, with the
    /// community of the rule `context`; without it, only an SNMPv3 request asks a context.
    #[serde(default)]
    pub context_over_community: bool,
    /// How an SNMPv3 request names an SNMP context where the device takes it from the user name
    /// rather than from the context name: the user it sends, written with `{user}` and
    /// `{context}`, such as `{user}-{context}`. The request then names the default context.
    pub context_user: Option<String>,
}

/// Why a profile was refused; it names the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileError {
    pub profile: String,
    pub message: String,
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the profile {}: {}", self.profile, self.message)
    }
}

impl std::error::Error for ProfileError {}

/// The most rows a getBulk request may ask for: more fit no UDP datagram of a usual MTU anyway.
pub const MAX_REPETITIONS: u32 = 1000;

/// The longest a request may wait, in seconds.
pub const MAX_TIMEOUT: f64 = 60.0;

/// What the profiles need to know of a scenario definition.
#[allow(dead_code)] // The build script checks the catalogue; the crate reads checked profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScenarioFacts {
    pub snmp: bool,
    pub probe: bool,
}

/// Reads and checks the profile in `text` of the file named `profile`.
pub fn parse(profile: &str, text: &str) -> Result<ProfileDef, ProfileError> {
    let definition: ProfileDef = toml::from_str(text).map_err(|e| ProfileError {
        profile: profile.to_owned(),
        message: e.to_string(),
    })?;
    definition.check(profile).map_err(|message| ProfileError {
        profile: profile.to_owned(),
        message,
    })?;
    Ok(definition)
}

/// The sub-identifiers of a dotted object identifier with at least two of them.
pub fn oid_arcs(text: &str) -> Option<Vec<u32>> {
    let arcs = text
        .strip_prefix('.')
        .unwrap_or(text)
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<u32>, _>>()
        .ok()?;
    (arcs.len() >= 2).then_some(arcs)
}

/// Whether `text` matches `pattern`, in which `*` stands for any text, the empty included.
pub fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.len() >= last.len() && rest.ends_with(last)
}

/// Whether a context rule names `{name}` and the context once each and nothing else in braces.
fn context_rule(rule: &str, name: &str) -> bool {
    let placeholder = format!("{{{name}}}");
    let rest = rule
        .replacen(&placeholder, "", 1)
        .replacen("{context}", "", 1);
    rule.matches(&placeholder).count() == 1
        && rule.matches("{context}").count() == 1
        && !rest.contains(['{', '}'])
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl ProfileDef {
    fn check(&self, file: &str) -> Result<(), String> {
        if self.name != file {
            return Err(format!("the name `{}` differs from the file's", self.name));
        }
        if !is_name(&self.name) {
            return Err("a profile's name is lower case letters, digits, and `-`".into());
        }
        if (self.name == GENERIC) != self.rules.is_empty() {
            return Err(format!(
                "the profile {GENERIC} matches no target by a rule, and every other profile needs \
                 one"
            ));
        }
        for rule in &self.rules {
            if rule.sys_object_id.is_empty() && rule.sys_descr.is_empty() {
                return Err("a rule names a sysObjectID or a sysDescr".into());
            }
            if let Some(bad) = rule.sys_object_id.iter().find(|o| oid_arcs(o).is_none()) {
                return Err(format!("`{bad}` is no object identifier"));
            }
            if rule
                .sys_descr
                .iter()
                .any(|p| p.trim_matches('*').is_empty())
            {
                return Err("a sysDescr pattern needs text besides `*`".into());
            }
        }
        let mut named: Vec<&str> = Vec::new();
        for scenario in self.scenarios.iter().chain(self.variants.iter().flatten()) {
            if named.contains(&scenario.as_str()) {
                return Err(format!("the scenario {scenario} is named twice"));
            }
            named.push(scenario);
        }
        if named.is_empty() {
            return Err("the profile names no scenario".into());
        }
        if self.variants.iter().any(Vec::is_empty) {
            return Err("a list of variants names no scenario".into());
        }
        self.check_quirks()?;
        self.check_answers()?;
        if self.name != GENERIC && self.device_checks.is_empty() && self.confirmed_by.is_empty() {
            return Err(
                "a profile that no recorded walk of a real device confirms names the device \
                 checks it still needs"
                    .into(),
            );
        }
        Ok(())
    }

    fn check_answers(&self) -> Result<(), String> {
        let mut answered = Vec::new();
        for answer in &self.provisional_answers {
            if answer.check == 0 || answer.check > self.device_checks.len() {
                return Err(format!(
                    "a provisional answer names the device check {}, of {}",
                    answer.check,
                    self.device_checks.len()
                ));
            }
            if answered.contains(&answer.check) {
                return Err(format!(
                    "the device check {} has two provisional answers",
                    answer.check
                ));
            }
            if answer.answer.trim().is_empty() || answer.source.trim().is_empty() {
                return Err(format!(
                    "the provisional answer to the device check {} needs its answer and source",
                    answer.check
                ));
            }
            answered.push(answer.check);
        }
        Ok(())
    }

    fn check_quirks(&self) -> Result<(), String> {
        let quirks = &self.quirks;
        if quirks
            .max_repetitions
            .is_some_and(|n| n == 0 || n > MAX_REPETITIONS)
        {
            return Err(format!(
                "max_repetitions is a number from 1 to {MAX_REPETITIONS}"
            ));
        }
        if quirks
            .timeout
            .is_some_and(|t| !t.is_finite() || t <= 0.0 || t > MAX_TIMEOUT)
        {
            return Err(format!(
                "the timeout is above 0 and at most {MAX_TIMEOUT} seconds"
            ));
        }
        if let Some(rule) = &quirks.context
            && !context_rule(rule, "community")
        {
            return Err(format!(
                "the context rule `{rule}` names {{community}} and {{context}} once each"
            ));
        }
        if quirks.context_over_community && quirks.context.is_none() {
            return Err("context_over_community needs the context rule `context`".into());
        }
        if let Some(rule) = &quirks.context_user
            && !context_rule(rule, "user")
        {
            return Err(format!(
                "the context rule `{rule}` names {{user}} and {{context}} once each"
            ));
        }
        Ok(())
    }
}

/// Checks the profiles against each other and against the scenario definitions: every scenario
/// a profile names is an SNMP scenario, every variant declares a probe, the profile `generic`
/// exists, and no two profiles match the same targets equally well.
#[allow(dead_code)] // The build script checks the catalogue; the crate reads checked profiles.
pub fn check_catalogue(
    profiles: &[ProfileDef],
    scenarios: &BTreeMap<String, ScenarioFacts>,
) -> Result<(), ProfileError> {
    let error = |profile: &str, message: String| ProfileError {
        profile: profile.to_owned(),
        message,
    };
    if !profiles.iter().any(|p| p.name == GENERIC) {
        return Err(error(
            GENERIC,
            "is missing; it serves every other target".into(),
        ));
    }
    for profile in profiles {
        for name in profile
            .scenarios
            .iter()
            .chain(profile.variants.iter().flatten())
        {
            match scenarios.get(name) {
                None => {
                    return Err(error(
                        &profile.name,
                        format!("no scenario is defined as {name}"),
                    ));
                }
                Some(facts) if !facts.snmp => {
                    return Err(error(
                        &profile.name,
                        format!("the scenario {name} is no SNMP scenario"),
                    ));
                }
                _ => {}
            }
        }
        for name in profile.variants.iter().flatten() {
            if !scenarios.get(name).is_some_and(|f| f.probe) {
                return Err(error(
                    &profile.name,
                    format!("the variant {name} declares no probe"),
                ));
            }
        }
    }
    for (i, a) in profiles.iter().enumerate() {
        for b in &profiles[i + 1..] {
            if a.priority == b.priority && overlap(a, b) {
                return Err(error(
                    &a.name,
                    format!(
                        "matches the targets of the profile {} equally well; a priority tells \
                         them apart",
                        b.name
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Whether two profiles have rules with the same sysDescr patterns and a common sysObjectID
/// prefix, or no prefix at all.
#[allow(dead_code)]
fn overlap(a: &ProfileDef, b: &ProfileDef) -> bool {
    let sorted = |v: &[String]| {
        let mut v = v.to_vec();
        v.sort();
        v
    };
    a.rules.iter().any(|ra| {
        b.rules.iter().any(|rb| {
            let same_oid = (ra.sys_object_id.is_empty() && rb.sys_object_id.is_empty())
                || ra
                    .sys_object_id
                    .iter()
                    .any(|o| rb.sys_object_id.iter().any(|p| oid_arcs(o) == oid_arcs(p)));
            same_oid && sorted(&ra.sys_descr) == sorted(&rb.sys_descr)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_texts_of_the_ticket_read_as_pinned() {
        assert_eq!(oid_arcs("1.3.6.1"), Some(vec![1, 3, 6, 1]));
        assert_eq!(oid_arcs(".1.3.6.1"), Some(vec![1, 3, 6, 1]));
        for refused in ["", "1..3", "1.3.x", "1"] {
            assert_eq!(oid_arcs(refused), None, "{refused}");
        }
    }
}
