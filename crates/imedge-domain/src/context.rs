//! SNMP contexts: a device that serves the tables of a VRF in an SNMP context of its own, as Cisco
//! does, names its contexts and their VRFs in the records of type `snmp_context`, keyed by the
//! context with the field `vrf`. The collector asks each of them for the scenarios that ask every
//! context of a target.

use crate::record::{FieldValue, InventoryRecord};

/// An SNMP context of a target and the VRF whose tables it serves.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SnmpContext {
    pub name: String,
    pub vrf: String,
}

impl SnmpContext {
    /// The record type that names a context and its VRF.
    pub const RECORD: &str = "snmp_context";

    /// The contexts the records of one target name, ordered by name, each once. A record names
    /// one when it is of type `snmp_context` and both its context and its VRF are not empty; a
    /// context that maps to no VRF serves no VRF's tables.
    pub fn named_by(records: &[InventoryRecord]) -> Vec<SnmpContext> {
        let text = |record: &InventoryRecord, field: &str| match record.get(field) {
            Some(FieldValue::Text(text)) if !text.is_empty() => Some(text.clone()),
            _ => None,
        };
        let mut contexts: Vec<SnmpContext> = records
            .iter()
            .filter(|r| r.kind == Self::RECORD)
            .filter_map(|r| {
                Some(SnmpContext {
                    name: text(r, "snmp_context")?,
                    vrf: text(r, "vrf")?,
                })
            })
            .collect();
        contexts.sort();
        contexts.dedup_by(|a, b| a.name == b.name);
        contexts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(name: &str, vrf: Option<&str>) -> InventoryRecord {
        InventoryRecord {
            kind: "snmp_context".into(),
            key: vec![("snmp_context".into(), FieldValue::Text(name.into()))],
            fields: vrf
                .map(|v| ("vrf".into(), FieldValue::Text(v.into())))
                .into_iter()
                .collect(),
        }
    }

    #[test]
    fn the_context_records_with_a_vrf_name_the_contexts() {
        let mut other = context("vrf-green", Some("GREEN"));
        other.kind = "vrf".into();
        let records = [
            context("vrf-red", Some("RED")),
            context("vrf-blue", Some("BLUE")),
            context("bridge-10", Some("")),
            context("bridge-20", None),
            other,
            context("vrf-red", Some("RED")),
        ];
        assert_eq!(
            SnmpContext::named_by(&records),
            [
                SnmpContext {
                    name: "vrf-blue".into(),
                    vrf: "BLUE".into()
                },
                SnmpContext {
                    name: "vrf-red".into(),
                    vrf: "RED".into()
                },
            ]
        );
    }
}
