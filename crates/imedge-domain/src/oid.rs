//! The dotted form of an object identifier, such as `1.3.6.1.2.1.1.1.0`, read in one place. The
//! build script includes this file for the definitions it checks, so it uses no other module of
//! the crate.

/// The arcs of a dotted object identifier, or `None` where `text` is not one.
///
/// - A leading dot is allowed, as net-snmp prints one.
/// - Every arc is a decimal number that fits a `u32`, so the empty text and an empty arc are
///   refused.
/// - At least two arcs must stand, as in every object identifier (X.690 §8.19).
pub fn arcs(text: &str) -> Option<Vec<u32>> {
    let arcs = text
        .strip_prefix('.')
        .unwrap_or(text)
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<u32>, _>>()
        .ok()?;
    (arcs.len() >= 2).then_some(arcs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_texts_of_the_ticket_read_as_pinned() {
        assert_eq!(arcs("1.3.6.1"), Some(vec![1, 3, 6, 1]));
        assert_eq!(arcs(".1.3.6.1"), Some(vec![1, 3, 6, 1]));
        for refused in ["", "1..3", "1.3.x", "1", ".", "1.3.", "1.3.4294967296"] {
            assert_eq!(arcs(refused), None, "{refused}");
        }
    }
}
