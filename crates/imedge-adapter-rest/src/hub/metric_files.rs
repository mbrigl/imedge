//! The RRD files of the hub's registry, read-only: the files the change streams of the edge nodes
//! report and the files of the hub's own metric stores, each with the definitions of its data
//! sources and archives as its fields. A file is bound through the target it measures as its
//! parent, and the tenant the hub recorded when the file was first reported decides which token
//! reaches it (API-versioned-rest-management §14): a file stays its tenant's when its target is
//! deleted, a file that never had a target belongs to the default tenant, and a file without a
//! recorded tenant reaches no token.

use imedge_app::resources::Role;

use super::{NODE, TARGET, field, read_only};
use crate::description::{Binding, Description, FieldKind};

pub const METRIC_FILE: &str = "metric-file";

/// The type of RRD files.
pub fn description() -> Description {
    let text =
        |name, required, description| field(name, FieldKind::Text, required, None, description);
    let integer = |name, description| field(name, FieldKind::Integer, false, None, description);
    Description {
        name: METRIC_FILE,
        path: "metric-files",
        summary: "An RRD file of a metric store, with the definitions of its data sources and \
                  archives",
        fields: vec![
            field(
                "target",
                FieldKind::Reference(TARGET),
                false,
                None,
                "The target the file measures; null for a file that never had one, such as one \
                 the hub's own receivers keep for a device that matches no target",
            ),
            field(
                "node",
                FieldKind::Reference(NODE),
                false,
                None,
                "The edge node whose metric store keeps the file; null for a file of the hub's \
                 own metric stores",
            ),
            text(
                "store",
                true,
                "The UUID of the metric store that keeps the file",
            ),
            text(
                "filename",
                true,
                "The name of the file below its metric store",
            ),
            text(
                "device",
                false,
                "The measured device as the hub's own receivers name it; null for a file of an \
                 edge node",
            ),
            text(
                "metric",
                true,
                "The metric, such as if_traffic; empty for the check of a device itself",
            ),
            text(
                "instance",
                false,
                "The measured instance, such as an interface index",
            ),
            text(
                "tags",
                false,
                "Further tags of the measured instance, a JSON text",
            ),
            integer(
                "step",
                "The step of the file, in seconds; null where unknown",
            ),
            text(
                "format-version",
                false,
                "The version of the RRD format, such as 0003; null where unknown",
            ),
            integer(
                "header-size",
                "The size of the file's header, in bytes; null where unknown",
            ),
            field(
                "data-sources",
                FieldKind::Object,
                true,
                None,
                "The data sources by their place in the file, 001 first, each with name, label, \
                 type, heartbeat, min, and max, a bound null where it is unknown",
            ),
            field(
                "archives",
                FieldKind::Object,
                true,
                None,
                "The archives by their place in the file, 001 first, each with function, xff, \
                 steps, and rows",
            ),
        ],
        binding: Binding::Parent("target"),
        read_role: Role::Read,
        write_role: Role::Admin,
        operations: read_only(),
        filters: vec!["target", "node", "store", "device", "metric"],
        required: Vec::new(),
        requirements: Vec::new(),
        recorded_tenant: true,
        extensions: Vec::new(),
    }
}
