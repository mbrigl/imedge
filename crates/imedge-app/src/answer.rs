//! What a poll of a target got: its whole answer, part of it, or none. A target's answer is
//! joined from the answers of its parts, such as its SNMP contexts, the columns of a table, the
//! walks of a request, or the probes of its plan, by one rule: whole only where every part is
//! whole, none only where no part answered, and partial otherwise. Absence is no answer: a
//! timeout, an error, or a walk cut short never counts as an empty answer.

/// The outcome of a poll of a target, or of one part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The target answered all that was asked, an empty table included, so that what it
    /// yielded is all it holds of it.
    Whole,
    /// The target answered some of what was asked, such as one context of two, or a walk cut
    /// short; what it yielded is not all it holds.
    Partial,
    /// The target did not answer: a timeout, an error, or no credential to ask it with.
    None,
}

impl Answer {
    /// The answer of a target of which `self` and `other` are parts: whole where both are
    /// whole, none where neither answered, partial otherwise.
    #[must_use]
    pub fn join(self, other: Answer) -> Answer {
        match (self, other) {
            (Answer::Whole, Answer::Whole) => Answer::Whole,
            (Answer::None, Answer::None) => Answer::None,
            _ => Answer::Partial,
        }
    }

    /// Whether the answer is whole, the only answer on which a node may decide on what a target
    /// lacks, such as deleting its records that no poll yielded.
    #[must_use]
    pub fn is_whole(self) -> bool {
        self == Answer::Whole
    }
}

#[cfg(test)]
mod tests {
    use super::Answer;

    const ALL: [Answer; 3] = [Answer::Whole, Answer::Partial, Answer::None];

    // The design revision of 2026-11-26, ticket 01: one rule joins the answers of a target's
    // parts, pinned for whole, partial, and none on each side.
    // Verifies: OPS-edges-switch-one-by-one
    #[test]
    fn a_target_answered_whole_only_where_every_part_did() {
        use Answer::{None as N, Partial as P, Whole as W};
        let table = [
            (W, W, W),
            (W, P, P),
            (W, N, P),
            (P, W, P),
            (P, P, P),
            (P, N, P),
            (N, W, P),
            (N, P, P),
            (N, N, N),
        ];
        for (left, right, joined) in table {
            assert_eq!(left.join(right), joined, "{left:?} joined with {right:?}");
        }
        assert!(W.is_whole());
        assert!(!P.is_whole());
        assert!(!N.is_whole());
    }

    #[test]
    fn the_join_does_not_depend_on_the_order_of_the_parts() {
        for a in ALL {
            for b in ALL {
                assert_eq!(a.join(b), b.join(a));
                for c in ALL {
                    assert_eq!(a.join(b).join(c), a.join(b.join(c)));
                }
            }
        }
    }
}
