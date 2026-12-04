//! The hub's registry: the resource types the hub serves. The nodes, the inventory records, the
//! traps, and the RRD files of `metric_files` are read-only here: the hub link registers the
//! nodes, the change streams of the nodes write the inventory and the RRD files, and their trap
//! streams the traps. The targets, the credentials, the lifecycles and environments of a tenant,
//! the discovery rules and candidates of `discovery`, and the places, racks, and devices of
//! `places` are written over REST; the shared lifecycles and environments and the reference data of
//! `reference` only the hub's command writes (API-versioned-rest-management §15).
//!
//! Each type that the configuration source reads declares the distribution hook (§22), as
//! `imedge_app::resources::CONFIGURATION_READS` lists them.

use imedge_app::resources::Role;

use crate::description::{
    Binding, Description, Extension, Field, FieldKind, Operation, Registry, Requirement, Rule,
};

pub mod discovery;
pub mod metric_files;
pub mod places;
pub mod reference;

/// The longest name of a node, as the hub link takes it.
const NAME_LENGTH: usize = 255;

/// The longest name of a credential, a lifecycle, or an environment, and the longest secret of a
/// credential, as the central schema of the PHP hub keeps them.
const SHORT_NAME_LENGTH: usize = 64;

/// The longest name of an SNMPv3 user (RFC 3414 §2.4 counts 32 octets).
const USER_LENGTH: usize = 32;

/// The shortest SNMPv3 passphrase, in octets (RFC 3414 §11.2).
const PASSPHRASE_OCTETS: usize = 8;

/// The kinds of the hub's registry, as its repository knows them.
pub const NODE: &str = "node";
pub const TARGET: &str = "target";
pub const INVENTORY_RECORD: &str = "inventory-record";
pub const CREDENTIAL: &str = "credential";
pub const LIFECYCLE: &str = "lifecycle";
pub const ENVIRONMENT: &str = "environment";
pub const TRAP: &str = "trap";

/// The SNMP versions of a credential.
pub const SNMP_VERSIONS: &[&str] = &["1", "2c", "3"];

/// The SNMPv3 security levels of a credential.
pub const SECURITY_LEVELS: &[&str] = &["noAuthNoPriv", "authNoPriv", "authPriv"];

/// The SNMPv3 authentication protocols of a credential.
pub const AUTH_PROTOCOLS: &[&str] = &["md5", "sha1", "sha224", "sha256", "sha384", "sha512"];

/// The SNMPv3 privacy protocols of a credential.
pub const PRIV_PROTOCOLS: &[&str] = &[
    "des", "des3", "aes128", "aes192", "aes192c", "aes256", "aes256c",
];

/// The write-only fields of a credential: its secrets.
pub const CREDENTIAL_SECRETS: &[&str] = &["community", "auth-key", "priv-key"];

/// The types the hub registers.
pub fn descriptions() -> Vec<Description> {
    let mut types = vec![
        node(),
        credential(),
        lifecycle(),
        environment(),
        target(),
        inventory_record(),
        trap(),
        metric_files::description(),
    ];
    types.extend(discovery::descriptions());
    types.extend(places::descriptions());
    types.extend(reference::descriptions());
    types
}

fn read_only() -> Vec<Operation> {
    vec![Operation::List, Operation::Get]
}

fn all() -> Vec<Operation> {
    vec![
        Operation::List,
        Operation::Get,
        Operation::Create,
        Operation::Update,
        Operation::Delete,
    ]
}

fn field(
    name: &'static str,
    kind: FieldKind,
    required: bool,
    rule: Option<Rule>,
    description: &'static str,
) -> Field {
    Field {
        name,
        kind,
        required,
        rule,
        description,
    }
}

fn node() -> Description {
    Description {
        name: NODE,
        path: "nodes",
        summary: "A node the hub knows: an edge node, or the hub itself, with the health the hub \
                  link reports",
        fields: vec![
            field(
                "name",
                FieldKind::Text,
                true,
                Some(Rule::Length(NAME_LENGTH)),
                "The name of the node, unique among the hub's nodes",
            ),
            field(
                "connected",
                FieldKind::Boolean,
                false,
                None,
                "Whether a hub link of the node is up",
            ),
            field(
                "version",
                FieldKind::Text,
                false,
                None,
                "The version of the node's program, as its last hub link named it",
            ),
            field(
                "buffers",
                FieldKind::Object,
                false,
                None,
                "The fill of the node's buffers by name, each with used, capacity, and dropped, \
                 as the node last reported it",
            ),
            field(
                "metric-stores",
                FieldKind::Object,
                false,
                None,
                "The state of the node's metric stores by UUID, each with name, files, and \
                 scheduled-deletions, as the node last reported it",
            ),
        ],
        binding: Binding::OwnTenant,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: read_only(),
        filters: vec!["name"],
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: vec![Extension::Distribution],
    }
}

/// What a credential must hold to be usable: the community and the security level noAuthNoPriv
/// for SNMPv1 and SNMPv2c, the user for SNMPv3, and the protocol and the passphrase of each
/// security its level asks for.
const CREDENTIAL_REQUIREMENTS: &[Requirement] = &[
    Requirement {
        when: "snmp-version",
        is: &["1", "2c"],
        requires: &["community"],
        allows: &[("security-level", &["noAuthNoPriv"])],
    },
    Requirement {
        when: "snmp-version",
        is: &["3"],
        requires: &["user"],
        allows: &[],
    },
    Requirement {
        when: "security-level",
        is: &["authNoPriv", "authPriv"],
        requires: &["auth-protocol", "auth-key"],
        allows: &[],
    },
    Requirement {
        when: "security-level",
        is: &["authPriv"],
        requires: &["priv-protocol", "priv-key"],
        allows: &[],
    },
];

fn credential() -> Description {
    let text = FieldKind::Text;
    let community = Some(Rule::Length(SHORT_NAME_LENGTH));
    let passphrase = Some(Rule::Octets(PASSPHRASE_OCTETS, SHORT_NAME_LENGTH));
    Description {
        name: CREDENTIAL,
        path: "credentials",
        summary: "The SNMP credential a node polls targets with; its secrets are write-only, and a \
                  read shows only whether each is set",
        fields: vec![
            field(
                "name",
                text,
                true,
                Some(Rule::Length(SHORT_NAME_LENGTH)),
                "The name of the credential, unique among its owner's credentials",
            ),
            field(
                "snmp-version",
                text,
                true,
                Some(Rule::OneOf(SNMP_VERSIONS)),
                "The SNMP version",
            ),
            field(
                "security-level",
                text,
                true,
                Some(Rule::OneOf(SECURITY_LEVELS)),
                "The SNMPv3 security level; SNMPv1 and SNMPv2c allow noAuthNoPriv alone",
            ),
            field(
                "user",
                text,
                false,
                Some(Rule::Length(USER_LENGTH)),
                "The SNMPv3 user",
            ),
            field(
                "community",
                text,
                false,
                community,
                "The community of SNMPv1 and SNMPv2c; write-only",
            ),
            field(
                "auth-protocol",
                text,
                false,
                Some(Rule::OneOf(AUTH_PROTOCOLS)),
                "The SNMPv3 authentication protocol",
            ),
            field(
                "auth-key",
                text,
                false,
                passphrase,
                "The SNMPv3 authentication passphrase, of 8 to 64 octets; write-only",
            ),
            field(
                "priv-protocol",
                text,
                false,
                Some(Rule::OneOf(PRIV_PROTOCOLS)),
                "The SNMPv3 privacy protocol",
            ),
            field(
                "priv-key",
                text,
                false,
                passphrase,
                "The SNMPv3 privacy passphrase, of 8 to 64 octets; write-only",
            ),
        ],
        binding: Binding::OwnTenant,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: all(),
        filters: vec!["name", "snmp-version"],
        required: Vec::new(),
        requirements: CREDENTIAL_REQUIREMENTS.to_vec(),
        recorded_tenant: false,
        extensions: CREDENTIAL_SECRETS
            .iter()
            .map(|s| Extension::WriteOnly(s))
            .chain([Extension::Distribution])
            .collect(),
    }
}

fn lifecycle() -> Description {
    let flag = |name, description| field(name, FieldKind::Boolean, false, None, description);
    Description {
        name: LIFECYCLE,
        path: "lifecycles",
        summary: "A phase in the life of a target, which decides whether it is polled and \
                  discovered; every token reads the shared ones",
        fields: vec![
            field(
                "name",
                FieldKind::Text,
                true,
                Some(Rule::Length(SHORT_NAME_LENGTH)),
                "The name of the lifecycle, unique among its owner's and the shared lifecycles",
            ),
            flag(
                "enabled",
                "Whether a target may be put in it; true by default",
            ),
            flag(
                "alarming",
                "Whether its targets raise alarms; false by default",
            ),
            flag(
                "monitoring",
                "Whether its targets are polled; false by default",
            ),
            flag(
                "discovery",
                "Whether its targets take part in discovery; false by default",
            ),
        ],
        binding: Binding::OwnTenantAndShared,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: all(),
        filters: vec!["name"],
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: vec![Extension::Distribution],
    }
}

fn environment() -> Description {
    Description {
        name: ENVIRONMENT,
        path: "environments",
        summary: "The environment of a target, such as production; every token reads the shared \
                  ones",
        fields: vec![
            field(
                "name",
                FieldKind::Text,
                true,
                Some(Rule::Length(SHORT_NAME_LENGTH)),
                "The name of the environment, unique among its owner's and the shared environments",
            ),
            field(
                "enabled",
                FieldKind::Boolean,
                false,
                None,
                "Whether a target may be put in it; true by default",
            ),
        ],
        binding: Binding::OwnTenantAndShared,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: all(),
        filters: vec!["name"],
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: vec![],
    }
}

fn target() -> Description {
    let reference = |name, kind, required, description| {
        field(
            name,
            FieldKind::Reference(kind),
            required,
            None,
            description,
        )
    };
    Description {
        name: TARGET,
        path: "targets",
        summary: "A device a node polls",
        fields: vec![
            field(
                "address",
                FieldKind::Text,
                true,
                Some(Rule::Address),
                "The IP address the node polls",
            ),
            field(
                "port",
                FieldKind::Integer,
                true,
                Some(Rule::Range(1, 65535)),
                "The UDP port the node polls, 161 as a rule",
            ),
            field(
                "label",
                FieldKind::Text,
                false,
                Some(Rule::Length(NAME_LENGTH)),
                "A label of the operator's",
            ),
            reference("node", NODE, false, "The node that polls the target"),
            reference(
                "credential",
                CREDENTIAL,
                true,
                "The credential the node polls the target with",
            ),
            reference("lifecycle", LIFECYCLE, true, "The lifecycle of the target"),
            reference(
                "environment",
                ENVIRONMENT,
                true,
                "The environment of the target",
            ),
        ],
        binding: Binding::OwnTenant,
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: all(),
        filters: vec!["node", "address", "credential", "lifecycle", "environment"],
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: vec![Extension::Distribution],
    }
}

fn inventory_record() -> Description {
    Description {
        name: INVENTORY_RECORD,
        path: "inventory-records",
        summary: "One item of the inventory of a target, as its node found it",
        fields: vec![
            field(
                "target",
                FieldKind::Reference(TARGET),
                true,
                None,
                "The target the record belongs to",
            ),
            field(
                "node",
                FieldKind::Reference(NODE),
                true,
                None,
                "The node whose change stream wrote the record",
            ),
            field(
                "record-type",
                FieldKind::Text,
                true,
                None,
                "The kind of the record, such as the interfaces of a device",
            ),
            field(
                "key",
                FieldKind::Object,
                true,
                None,
                "The fields that identify the record within its target",
            ),
            field(
                "fields",
                FieldKind::Object,
                true,
                None,
                "The further fields of the record",
            ),
        ],
        binding: Binding::Parent("target"),
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: read_only(),
        filters: vec!["target", "node", "record-type"],
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: vec![],
    }
}

fn trap() -> Description {
    let text = |name, description| field(name, FieldKind::Text, true, None, description);
    let integer = |name, description| field(name, FieldKind::Integer, true, None, description);
    Description {
        name: TRAP,
        path: "traps",
        summary: "An SNMP trap or inform a target sent to its edge node, as the hub read it from \
                  the node's trap stream; a list holds the newest first",
        fields: vec![
            field(
                "target",
                FieldKind::Reference(TARGET),
                true,
                None,
                "The target that sent the trap",
            ),
            field(
                "node",
                FieldKind::Reference(NODE),
                true,
                None,
                "The edge node that received the trap",
            ),
            text(
                "position",
                "The trap's place in the trap stream of its node, as milliseconds-sequence; with \
                 the node it identifies the trap",
            ),
            integer(
                "received",
                "When the node received the trap, in milliseconds since the Unix epoch",
            ),
            text("source", "The address the trap came from"),
            field(
                "snmp-version",
                FieldKind::Text,
                true,
                Some(Rule::OneOf(&["v1", "v2c", "v3"])),
                "The SNMP version of the trap",
            ),
            field(
                "kind",
                FieldKind::Text,
                true,
                Some(Rule::OneOf(&["trap", "inform"])),
                "Whether it was a trap or an inform, which the node acknowledged",
            ),
            text(
                "trap-oid",
                "The trap OID in dotted numbers; that of SNMPv2 for an SNMPv1 trap",
            ),
            integer("uptime", "The sender's uptime, in hundredths of a second"),
            field(
                "bindings",
                FieldKind::Object,
                true,
                None,
                "The variable bindings by their place, 001 first, each with oid, type, and value",
            ),
            field(
                "cut",
                FieldKind::Boolean,
                true,
                None,
                "Whether the node left out or shortened some of the bindings",
            ),
        ],
        binding: Binding::Parent("target"),
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: read_only(),
        filters: vec!["target", "node"],
        // A hub keeps up to 1,000 traps of each target: a list names its target.
        required: vec!["target"],
        requirements: Vec::new(),
        recorded_tenant: false,
        extensions: vec![],
    }
}

/// The hub's registry.
///
/// # Panics
/// Never: the tests hold that its descriptions form a registry.
pub fn registry() -> Registry {
    Registry::new(descriptions()).unwrap_or_else(|e| unreachable!("the hub's registry: {e}"))
}
