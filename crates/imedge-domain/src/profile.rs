//! Device profiles: which device family a target belongs to, which scenarios run on it, and how
//! a node talks to it. An operator adds a family by adding a file under `profiles/` of the
//! repository, checked when the crate builds like a scenario definition
//! (ARC-protocol-neutral-scenarios §5).
//!
//! A profile matches a target by the longest prefix of its sysObjectID, then by a pattern on its
//! sysDescr, then by its priority; a target that no profile matches gets the profile `generic`.

mod definition;

use std::sync::OnceLock;
use std::time::Duration;

pub use definition::ProvisionalAnswer;
use definition::{GENERIC, ProfileDef};
pub use definition::{ProfileError, glob};

use crate::Scenario;

mod catalog {
    include!(concat!(env!("OUT_DIR"), "/profiles.rs"));
}

/// What a target tells of itself: its sysObjectID and its sysDescr, where it answered them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceIdentity {
    pub sys_object_id: Option<Vec<u32>>,
    pub sys_descr: Option<String>,
}

/// One device profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    pub priority: i32,
    rules: Vec<Rule>,
    /// The scenarios that run on every target of the profile.
    pub scenarios: Vec<String>,
    /// The lists of vendor variants; of each, the first variant whose probe a target answers
    /// runs on it.
    pub variants: Vec<Vec<Variant>>,
    pub quirks: Quirks,
    /// What a real device of the family has to confirm.
    pub device_checks: Vec<String>,
    /// The recorded walks of real devices that confirm the profile.
    pub confirmed_by: Vec<String>,
    /// What public sources say to the device checks, each by its number from 1.
    pub provisional_answers: Vec<ProvisionalAnswer>,
}

/// A vendor variant of a scenario and its probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub scenario: String,
    pub probe: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
struct Rule {
    prefixes: Vec<Vec<u32>>,
    patterns: Vec<String>,
}

/// How a node talks to the targets of a profile, where they differ from the defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Quirks {
    /// The most rows one getBulk request of a table walk asks for.
    pub max_repetitions: Option<u32>,
    /// How long one request waits for its answer.
    pub timeout: Option<Duration>,
    /// How an SNMPv1 or SNMPv2c request names an SNMP context.
    pub context: Option<ContextRule>,
}

/// How an SNMPv1 or SNMPv2c request names an SNMP context: the community it sends, such as
/// `public@vlan10`. An SNMPv3 request names the context in its context name instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextRule(String);

impl ContextRule {
    /// The community that names `context` on a target whose community is `community`.
    pub fn community(&self, community: &str, context: &str) -> String {
        self.0
            .replacen("{community}", community, 1)
            .replacen("{context}", context, 1)
    }
}

/// How well a profile matches a target: the length of the longest sysObjectID prefix that
/// matched, then whether a sysDescr pattern matched, then the priority.
type Rank = (usize, bool, i32);

impl Rule {
    fn rank(&self, identity: &DeviceIdentity) -> Option<(usize, bool)> {
        let prefix = if self.prefixes.is_empty() {
            0
        } else {
            let oid = identity.sys_object_id.as_deref()?;
            self.prefixes
                .iter()
                .filter(|p| oid.starts_with(p))
                .map(Vec::len)
                .max()?
        };
        let described = !self.patterns.is_empty();
        if described {
            let text = identity.sys_descr.as_deref()?;
            if !self.patterns.iter().any(|p| glob(p, text)) {
                return None;
            }
        }
        Some((prefix, described))
    }
}

impl Profile {
    fn from_definition(d: ProfileDef) -> Self {
        let variants = d
            .variants
            .iter()
            .map(|list| {
                list.iter()
                    .map(|name| Variant {
                        scenario: name.clone(),
                        // The build checked that the variant is defined and declares a probe.
                        probe: Scenario::defined(name)
                            .ok()
                            .and_then(|s| s.probe)
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .collect();
        Profile {
            rules: d
                .rules
                .iter()
                .map(|r| Rule {
                    prefixes: r
                        .sys_object_id
                        .iter()
                        .filter_map(|o| definition::oid_arcs(o))
                        .collect(),
                    patterns: r.sys_descr.clone(),
                })
                .collect(),
            name: d.name,
            priority: d.priority,
            scenarios: d.scenarios,
            variants,
            quirks: Quirks {
                max_repetitions: d.quirks.max_repetitions,
                timeout: d.quirks.timeout.map(Duration::from_secs_f64),
                context: d.quirks.context.map(ContextRule),
            },
            device_checks: d.device_checks,
            confirmed_by: d.confirmed_by,
            provisional_answers: d.provisional_answers,
        }
    }

    fn rank(&self, identity: &DeviceIdentity) -> Option<Rank> {
        let (prefix, described) = self.rules.iter().filter_map(|r| r.rank(identity)).max()?;
        Some((prefix, described, self.priority))
    }

    /// The probes of every variant, each once: the object identifiers a node asks a target of
    /// the profile for before it selects the scenarios.
    pub fn probes(&self) -> Vec<Vec<u32>> {
        let mut probes: Vec<Vec<u32>> = Vec::new();
        for variant in self.variants.iter().flatten() {
            if !probes.contains(&variant.probe) {
                probes.push(variant.probe.clone());
            }
        }
        probes
    }

    /// The scenarios that run on a target of the profile which answered the probes in
    /// `answered`: every scenario of the profile, and of each list of variants the first one
    /// whose probe the target answered. A list none of whose probes it answered adds nothing.
    pub fn select(&self, answered: &[Vec<u32>]) -> Vec<String> {
        let mut selected = self.scenarios.clone();
        for list in &self.variants {
            if let Some(variant) = list.iter().find(|v| answered.contains(&v.probe)) {
                selected.push(variant.scenario.clone());
            }
        }
        selected
    }

    /// As [`Profile::select`], with the variants of `pinned` kept: of each list, the variant
    /// pinned to the target, whatever its probe answers now, else the first one whose probe it
    /// answers. Returns the scenarios and the variants to pin, one per list that has a variant,
    /// so that no later plan switches a target between variants.
    pub fn select_pinned(
        &self,
        answered: &[Vec<u32>],
        pinned: &[String],
    ) -> (Vec<String>, Vec<String>) {
        let mut selected = self.scenarios.clone();
        let mut pins = Vec::new();
        for list in &self.variants {
            let kept = list.iter().find(|v| pinned.contains(&v.scenario));
            let chosen = kept.or_else(|| list.iter().find(|v| answered.contains(&v.probe)));
            if let Some(variant) = chosen {
                selected.push(variant.scenario.clone());
                pins.push(variant.scenario.clone());
            }
        }
        (selected, pins)
    }
}

/// The profiles under `profiles/`, as the build embedded them.
#[derive(Debug)]
pub struct Profiles {
    profiles: Vec<Profile>,
}

impl Profiles {
    /// Every profile defined under `profiles/`.
    pub fn embedded() -> &'static Profiles {
        static PROFILES: OnceLock<Profiles> = OnceLock::new();
        PROFILES.get_or_init(|| Profiles::read(catalog::DEFINITIONS))
    }

    /// The profiles of the files, by name and text; a file that does not read is left out, since
    /// the build refused it.
    fn read(files: &[(&str, &str)]) -> Profiles {
        Profiles {
            profiles: files
                .iter()
                .filter_map(|(name, text)| definition::parse(name, text).ok())
                .map(Profile::from_definition)
                .collect(),
        }
    }

    /// Every profile, ordered by name.
    pub fn all(&self) -> &[Profile] {
        &self.profiles
    }

    /// The profile of that name.
    pub fn get(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name == name)
    }

    /// The profile that matches the target best, or `generic` when none matches. Of two that
    /// match equally well, the build ruled out all but a tie of patterns that both match; the
    /// first by name wins then.
    pub fn classify(&self, identity: &DeviceIdentity) -> &Profile {
        let mut best: Option<(Rank, &Profile)> = None;
        for profile in &self.profiles {
            if let Some(rank) = profile.rank(identity)
                && best.is_none_or(|(r, _)| rank > r)
            {
                best = Some((rank, profile));
            }
        }
        best.map(|(_, p)| p)
            .or_else(|| self.get(GENERIC))
            .unwrap_or_else(|| unreachable!("the build refuses a catalogue without `{GENERIC}`"))
    }
}

/// Checks the profile `text` of the file named `name`, as the build does with every file under
/// `profiles/`, without the checks against the other files.
pub fn check_profile(name: &str, text: &str) -> Result<(), ProfileError> {
    definition::parse(name, text).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(oid: &str, descr: &str) -> DeviceIdentity {
        DeviceIdentity {
            sys_object_id: definition::oid_arcs(oid),
            sys_descr: Some(descr.to_owned()),
        }
    }

    fn profile(name: &str, extra: &str) -> String {
        format!(
            "name = \"{name}\"\nscenarios = [\"system-info\"]\ndevice_checks = [\"x\"]\n{extra}"
        )
    }

    fn profiles(files: &[(&str, String)]) -> Profiles {
        let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
        Profiles::read(&files)
    }

    #[test]
    fn the_longest_prefix_wins_then_the_pattern_then_the_priority() {
        let catalogue = profiles(&[
            ("generic", profile("generic", "")),
            (
                "vendor",
                profile("vendor", "[[match]]\nsys_object_id = [\"1.3.6.1.4.1.9\"]\n"),
            ),
            (
                "family",
                profile(
                    "family",
                    "[[match]]\nsys_object_id = [\"1.3.6.1.4.1.9.12\"]\n",
                ),
            ),
            (
                "described",
                profile(
                    "described",
                    "[[match]]\nsys_object_id = [\"1.3.6.1.4.1.9\"]\nsys_descr = [\"*XE*\"]\n",
                ),
            ),
            (
                "preferred",
                profile(
                    "preferred",
                    "priority = 5\n[[match]]\nsys_object_id = [\"1.3.6.1.4.1.9\"]\n\
                     sys_descr = [\"*XE 17*\"]\n",
                ),
            ),
        ]);
        let name = |oid, descr| catalogue.classify(&identity(oid, descr)).name.clone();
        assert_eq!(name("1.3.6.1.4.1.9.12.3", "IOS-XE"), "family");
        assert_eq!(name("1.3.6.1.4.1.9.1.5", "IOS"), "vendor");
        assert_eq!(name("1.3.6.1.4.1.9.1.5", "IOS-XE 16"), "described");
        assert_eq!(name("1.3.6.1.4.1.9.1.5", "IOS-XE 17"), "preferred");
        assert_eq!(name("1.3.6.1.4.1.99", "IOS-XE 17"), "generic");
        assert_eq!(
            catalogue.classify(&DeviceIdentity::default()).name,
            "generic"
        );
    }

    #[test]
    fn a_pattern_stands_for_any_text_where_it_has_a_star() {
        assert!(glob("*NX-OS*", "Cisco NX-OS(tm) n9000"));
        assert!(glob("Linux *", "Linux host 6.1"));
        assert!(glob("exact", "exact"));
        assert!(!glob("exact", "exactly"));
        assert!(!glob("a*a", "a"));
        assert!(glob("a*b*c", "a-b-b-c"));
        assert!(!glob("*NX-OS*", "Cisco IOS"));
    }

    #[test]
    fn a_context_rule_writes_the_community_of_a_context() {
        let rule = ContextRule("{context}@{community}".into());
        assert_eq!(rule.community("public", "blue"), "blue@public");
    }
}
