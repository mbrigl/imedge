//! Recorded walks: SNMP responses captured from a device in the snmprec format of snmpsim, one
//! `oid|tag|value` per line. Tests replay them through a scenario's mapping, as snmpsim serves the
//! same file to the PHP node and to the SNMP adapter.

use crate::scenario::{RawValue, RawValues, SnmpRequest};

/// The objects of a recorded walk, in the order of the file.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedWalk {
    objects: Vec<(Vec<u32>, RawValue)>,
}

/// A line of a recorded walk that does not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line} of the recorded walk: {reason}")]
pub struct WalkError {
    pub line: usize,
    pub reason: String,
}

impl RecordedWalk {
    /// Reads the snmprec text. A variation module, such as `2:numeric`, is refused: a recorded
    /// walk answers the same on every poll.
    pub fn parse(text: &str) -> Result<Self, WalkError> {
        let mut objects = Vec::new();
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let error = |reason: &str| WalkError {
                line: i + 1,
                reason: reason.to_owned(),
            };
            let mut parts = line.splitn(3, '|');
            let (Some(oid), Some(tag), Some(value)) = (parts.next(), parts.next(), parts.next())
            else {
                return Err(error("no oid|tag|value"));
            };
            let oid = crate::oid::arcs(oid).ok_or_else(|| error("no object identifier"))?;
            let value =
                raw(tag, value).ok_or_else(|| error("a tag or value that does not read"))?;
            objects.push((oid, value));
        }
        Ok(RecordedWalk { objects })
    }

    /// What the device answers to a request: the exact objects of a get, every object below the
    /// columns of a table.
    pub fn answer(&self, request: &SnmpRequest) -> RawValues {
        let (roots, exact) = match request {
            SnmpRequest::Get(oids) => (oids, true),
            SnmpRequest::Table(columns) => (columns, false),
            // A recorded walk holds the default context only.
            SnmpRequest::InContexts(request) => return self.answer(request),
        };
        self.objects
            .iter()
            .filter(|(oid, _)| {
                roots.iter().any(|root| {
                    if exact {
                        oid == root
                    } else {
                        oid.len() > root.len() && oid.starts_with(root)
                    }
                })
            })
            .map(|(oid, value)| (dotted(oid), value.clone()))
            .collect()
    }
}

fn dotted(arcs: &[u32]) -> String {
    arcs.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

fn hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// The value of a tag of snmpsim: the BER tag in decimal, with `x` for a value in hexadecimal.
fn raw(tag: &str, value: &str) -> Option<RawValue> {
    Some(match tag {
        "2" | "65" | "66" | "67" | "70" => RawValue::Integer(value.parse().ok()?),
        "4" | "68" => RawValue::Octets(value.as_bytes().to_vec()),
        "4x" | "68x" => RawValue::Octets(hex(value)?),
        "6" => RawValue::ObjectIdentifier(crate::oid::arcs(value)?),
        "64" => RawValue::IpAddress(value.parse::<std::net::Ipv4Addr>().ok()?.octets()),
        "64x" => RawValue::IpAddress(hex(value)?.try_into().ok()?),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_answers_gets_and_tables() {
        let walk = RecordedWalk::parse(
            "1.3.6.1.2.1.1.5.0|4|sw1\n1.3.6.1.2.1.2.2.1.6.1|4x|00163e000102\n\
             1.3.6.1.2.1.2.2.1.10.1|65|7\n1.3.6.1.2.1.4.20.1.1.192.0.2.1|64|192.0.2.1\n",
        )
        .unwrap();
        let get = walk.answer(&SnmpRequest::Get(vec![vec![1, 3, 6, 1, 2, 1, 1, 5, 0]]));
        assert_eq!(
            get,
            [(
                "1.3.6.1.2.1.1.5.0".to_owned(),
                RawValue::Octets(b"sw1".to_vec())
            )]
        );
        let table = walk.answer(&SnmpRequest::Table(vec![vec![
            1, 3, 6, 1, 2, 1, 2, 2, 1, 6,
        ]]));
        assert_eq!(
            table,
            [(
                "1.3.6.1.2.1.2.2.1.6.1".to_owned(),
                RawValue::Octets(vec![0, 0x16, 0x3e, 0, 1, 2])
            )]
        );
    }

    #[test]
    fn an_object_identifier_reads_with_a_leading_dot_and_two_arcs_at_least() {
        let walk =
            RecordedWalk::parse(".1.3.6.1.2.1.1.5.0|4|sw1\n.1.3.6.1.2.1.1.2.0|6|.1.3.6.1.4.1.9\n")
                .unwrap();
        let get = walk.answer(&SnmpRequest::Get(vec![
            vec![1, 3, 6, 1, 2, 1, 1, 5, 0],
            vec![1, 3, 6, 1, 2, 1, 1, 2, 0],
        ]));
        assert_eq!(
            get,
            [
                (
                    "1.3.6.1.2.1.1.5.0".to_owned(),
                    RawValue::Octets(b"sw1".to_vec())
                ),
                (
                    "1.3.6.1.2.1.1.2.0".to_owned(),
                    RawValue::ObjectIdentifier(vec![1, 3, 6, 1, 4, 1, 9])
                ),
            ]
        );
        let oid = RecordedWalk::parse("1|4|sw1\n").unwrap_err();
        assert_eq!(oid.line, 1);
        assert_eq!(oid.reason, "no object identifier");
        let value = RecordedWalk::parse("1.3.6.1.2.1.1.2.0|6|1\n").unwrap_err();
        assert_eq!(value.line, 1);
        assert_eq!(value.reason, "a tag or value that does not read");
    }

    #[test]
    fn a_variation_module_is_refused() {
        let error = RecordedWalk::parse("1.3.6.1.2.1.1.3.0|67:numeric|rate=100").unwrap_err();
        assert_eq!(error.line, 1);
    }
}
