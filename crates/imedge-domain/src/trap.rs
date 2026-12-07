//! A trap: an SNMP trap or inform a target sent to an edge node, as the node keeps it in its state
//! store and offers it in its trap stream (API-hub-link-drops-deleted-nodes §7). A trap comes from
//! the network, so its texts are cut to [`TRAP_TEXT_AT_MOST`] before the node keeps it.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::net::IpAddr;

use uuid::Uuid;

use crate::StreamPosition;

/// How many traps of one target the node keeps by default (API-hub-link-drops-deleted-nodes §7).
pub const TRAPS_PER_TARGET: u32 = 1_000;

/// How long the node keeps a trap: 72 hours (API-hub-link-drops-deleted-nodes §7).
pub const TRAPS_KEPT_FOR_MS: u64 = 72 * 3_600 * 1_000;

/// The most traps the node keeps of all its targets together, the oldest going first past it, so
/// that the bound per target times many targets cannot fill the state store.
pub const TRAPS_AT_MOST: u64 = 500_000;

/// The most bytes of text a kept trap holds: its trap OID and the object identifiers, types, and
/// values of its variable bindings. A trap over it keeps the bindings that fit and is marked cut.
pub const TRAP_TEXT_AT_MOST: usize = 4 * 1_024;

/// The most bytes of the text of one value; a longer value is cut at a character boundary.
pub const VALUE_TEXT_AT_MOST: usize = 1_024;

/// The version of SNMP a trap came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrapVersion {
    V1,
    V2c,
    V3,
}

impl TrapVersion {
    /// The name of the version, as `v1`, `v2c`, or `v3`.
    pub fn name(self) -> &'static str {
        match self {
            TrapVersion::V1 => "v1",
            TrapVersion::V2c => "v2c",
            TrapVersion::V3 => "v3",
        }
    }

    /// The version of that name.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "v1" => Some(TrapVersion::V1),
            "v2c" => Some(TrapVersion::V2c),
            "v3" => Some(TrapVersion::V3),
            _ => None,
        }
    }
}

/// Whether a trap was a trap, which its sender does not have acknowledged, or an inform, which the
/// node acknowledged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrapKind {
    Trap,
    Inform,
}

impl TrapKind {
    /// The name of the kind, as `trap` or `inform`.
    pub fn name(self) -> &'static str {
        match self {
            TrapKind::Trap => "trap",
            TrapKind::Inform => "inform",
        }
    }

    /// The kind of that name.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "trap" => Some(TrapKind::Trap),
            "inform" => Some(TrapKind::Inform),
            _ => None,
        }
    }
}

/// One variable binding of a trap, as text: its object identifier in dotted numbers, the type of
/// its value, such as `integer` or `octet-string`, and the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrapBinding {
    pub oid: String,
    pub kind: String,
    pub value: String,
}

impl TrapBinding {
    fn text_len(&self) -> usize {
        self.oid
            .len()
            .saturating_add(self.kind.len())
            .saturating_add(self.value.len())
    }
}

/// A trap as the node received it from a target: when it arrived, from which address, in which
/// version, whether as a trap or an inform, its trap OID (that of SNMPv2 for an SNMPv1 trap, as
/// RFC 3584 §3.1 derives it), the sender's uptime in hundredths of a second, and its variable
/// bindings. `cut` says that the node left out or shortened some of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trap {
    pub received_ms: u64,
    pub source: IpAddr,
    pub version: TrapVersion,
    pub kind: TrapKind,
    pub trap_oid: String,
    pub uptime: u32,
    pub bindings: Vec<TrapBinding>,
    pub cut: bool,
}

impl Trap {
    /// The trap within [`TRAP_TEXT_AT_MOST`] bytes of text: each value cut to
    /// [`VALUE_TEXT_AT_MOST`] bytes, then the bindings that fit after the trap OID, in their order;
    /// the rest are left out. Either marks it cut.
    #[must_use]
    pub fn bounded(mut self) -> Self {
        cut_text(&mut self.trap_oid, VALUE_TEXT_AT_MOST, &mut self.cut);
        let mut used = self.trap_oid.len();
        let mut kept = 0usize;
        for binding in &mut self.bindings {
            cut_text(&mut binding.oid, VALUE_TEXT_AT_MOST, &mut self.cut);
            cut_text(&mut binding.kind, VALUE_TEXT_AT_MOST, &mut self.cut);
            cut_text(&mut binding.value, VALUE_TEXT_AT_MOST, &mut self.cut);
            let next = used.saturating_add(binding.text_len());
            if next > TRAP_TEXT_AT_MOST {
                break;
            }
            used = next;
            kept = kept.saturating_add(1);
        }
        if kept < self.bindings.len() {
            self.bindings.truncate(kept);
            self.cut = true;
        }
        self
    }

    /// The bytes of text the trap holds, which [`Self::bounded`] keeps within
    /// [`TRAP_TEXT_AT_MOST`].
    pub fn text_len(&self) -> usize {
        self.bindings.iter().fold(self.trap_oid.len(), |sum, b| {
            sum.saturating_add(b.text_len())
        })
    }
}

/// Cuts `text` to at most `at_most` bytes at a character boundary, and marks `cut` where it did.
fn cut_text(text: &mut String, at_most: usize, cut: &mut bool) {
    if text.len() <= at_most {
        return;
    }
    let mut end = at_most;
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.truncate(end);
    *cut = true;
}

/// A trap the node keeps: its position in the trap stream, the target it came from, and the trap.
/// The node UUID and the position identify it stably (API-hub-link-drops-deleted-nodes §7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptTrap {
    pub position: StreamPosition,
    pub target: Uuid,
    pub trap: Trap,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trap(bindings: Vec<TrapBinding>) -> Trap {
        Trap {
            received_ms: 1,
            source: "192.0.2.1".parse().unwrap(),
            version: TrapVersion::V2c,
            kind: TrapKind::Trap,
            trap_oid: "1.3.6.1.6.3.1.1.5.3".into(),
            uptime: 100,
            bindings,
            cut: false,
        }
    }

    fn binding(value: &str) -> TrapBinding {
        TrapBinding {
            oid: "1.3.6.1.2.1.2.2.1.1.7".into(),
            kind: "octet-string".into(),
            value: value.into(),
        }
    }

    #[test]
    fn a_small_trap_is_kept_whole() {
        let small = trap(vec![binding("up"), binding("down")]);
        assert_eq!(small.clone().bounded(), small);
    }

    #[test]
    fn a_long_value_is_cut_at_a_character_boundary() {
        // A two-byte character across the bound: the cut must not split it.
        let long = format!("x{}", "ä".repeat(VALUE_TEXT_AT_MOST));
        let bounded = trap(vec![binding(&long)]).bounded();
        assert!(bounded.cut);
        let value = &bounded.bindings[0].value;
        assert_eq!(value.len(), VALUE_TEXT_AT_MOST - 1);
        assert!(value[1..].chars().all(|c| c == 'ä'));
    }

    #[test]
    fn a_trap_of_many_bindings_keeps_those_that_fit() {
        // The largest trap a datagram carries, about 64 KiB of bindings of 1 KiB each.
        let bindings: Vec<_> = (0..64).map(|_| binding(&"x".repeat(1_000))).collect();
        let bounded = trap(bindings).bounded();
        assert!(bounded.cut);
        assert!(bounded.text_len() <= TRAP_TEXT_AT_MOST);
        assert_eq!(bounded.bindings.len(), 3);
    }

    #[test]
    fn versions_and_kinds_are_read_back_by_their_names() {
        for version in [TrapVersion::V1, TrapVersion::V2c, TrapVersion::V3] {
            assert_eq!(TrapVersion::named(version.name()), Some(version));
        }
        for kind in [TrapKind::Trap, TrapKind::Inform] {
            assert_eq!(TrapKind::named(kind.name()), Some(kind));
        }
        assert_eq!(TrapVersion::named("v4"), None);
    }
}
