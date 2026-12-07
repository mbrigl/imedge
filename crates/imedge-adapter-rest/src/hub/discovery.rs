//! The discovery of the hub's registry: the discovery rules, each with the credential it tries and
//! the settings of its implementation, and the discovery candidates a rule found through a node.
//! Both are bound to their own tenant and written over REST by the role `admin`. A candidate's
//! credential reaches its node in the node's assignment, so the type of candidates declares the
//! distribution hook (API-versioned-rest-management §22); no edge node receives a rule.

use imedge_app::resources::Role;

use super::{CREDENTIAL, NODE, all, field};
use crate::description::{Binding, Description, Extension, FieldKind, Rule};

pub const DISCOVERY_RULE: &str = "discovery-rule";
pub const DISCOVERY_CANDIDATE: &str = "discovery-candidate";

/// The states of a candidate.
pub const CANDIDATE_STATES: &[&str] = &["pending", "reachable", "failing", "disabled"];

/// The longest name of a rule and the longest name of its implementation, as the central schema
/// of the PHP hub keeps them.
const RULE_NAME_LENGTH: usize = 128;

/// The largest settings of a rule, in octets: a text of the central schema.
const SETTINGS_OCTETS: usize = 65_535;

/// The largest time in milliseconds since the Unix epoch.
const MILLISECONDS: Rule = Rule::Range(0, i64::MAX);

/// The types of the discovery, a rule before the candidates that name it.
pub fn descriptions() -> Vec<Description> {
    vec![rule(), candidate()]
}

fn reference(
    name: &'static str,
    kind: &'static str,
    description: &'static str,
) -> crate::description::Field {
    field(name, FieldKind::Reference(kind), true, None, description)
}

fn rule() -> Description {
    Description {
        name: DISCOVERY_RULE,
        path: "discovery-rules",
        summary: "A rule that names where discovery looks for devices and the credential it tries",
        fields: vec![
            field(
                "name",
                FieldKind::Text,
                true,
                Some(Rule::Length(RULE_NAME_LENGTH)),
                "The name of the rule, unique among its owner's rules regardless of case",
            ),
            reference("credential", CREDENTIAL, "The credential discovery tries"),
            field(
                "implementation",
                FieldKind::Text,
                true,
                Some(Rule::Length(RULE_NAME_LENGTH)),
                "The implementation that yields the addresses to try, as the client names it",
            ),
            field(
                "settings",
                FieldKind::Text,
                true,
                Some(Rule::Json(SETTINGS_OCTETS)),
                "The settings of the implementation, a JSON object as text, such as \
                 {\"seed\": [\"192.0.2.1-254\"]}",
            ),
        ],
        binding: Binding::OwnTenant,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: all(),
        filters: vec!["name", "credential", "implementation"],
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: Vec::new(),
    }
}

fn candidate() -> Description {
    let time = |name, description| {
        field(
            name,
            FieldKind::Integer,
            false,
            Some(MILLISECONDS),
            description,
        )
    };
    Description {
        name: DISCOVERY_CANDIDATE,
        path: "discovery-candidates",
        summary: "A device a discovery rule found through a node, and whether it answers",
        fields: vec![
            reference("rule", DISCOVERY_RULE, "The rule that found the candidate"),
            reference(
                "node",
                NODE,
                "The node that found the candidate and tries it",
            ),
            reference(
                "credential",
                CREDENTIAL,
                "The credential the candidate answered to",
            ),
            field(
                "address",
                FieldKind::Text,
                true,
                Some(Rule::Address),
                "The IP address of the candidate; one candidate of a rule and a node per address",
            ),
            field(
                "port",
                FieldKind::Integer,
                true,
                Some(Rule::Range(1, 65535)),
                "The UDP port, 161 as a rule",
            ),
            field(
                "state",
                FieldKind::Text,
                true,
                Some(Rule::OneOf(CANDIDATE_STATES)),
                "Whether the candidate answers",
            ),
            time(
                "last-reachable",
                "When the candidate last answered, in milliseconds since the Unix epoch",
            ),
            time(
                "last-check",
                "When the candidate was last tried, in milliseconds since the Unix epoch",
            ),
        ],
        binding: Binding::OwnTenant,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: all(),
        filters: vec!["rule", "node", "credential", "address", "state"],
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: vec![Extension::Distribution],
    }
}
