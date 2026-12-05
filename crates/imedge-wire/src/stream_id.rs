//! A stream position as a reader of a Redis stream names it in a command. The readers of a PHP
//! node name positions so on the local socket and the peer link, and Redis refuses a position it
//! cannot read with [`INVALID_POSITION`](crate::jsonrpc::INVALID_POSITION). The compat RPC reads
//! them for `getDbStream` and `snmp.streamDiscoveryJobResults`, and the PHP-hub adapter for the
//! hub's reads of the change stream (ARC-php-schema-in-shared-crate, *Out of scope*). The `$` that
//! only the hub asks from is the PHP-hub adapter's to read.

use std::fmt;
use std::str::FromStr;

/// A stream position in the form of a Redis stream ID. Which of them a command takes, and the
/// sequence number it fills in for an ID without one, is the command's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamId {
    /// `-`: the lowest position.
    First,
    /// `+`: the highest position.
    Last,
    /// `<ms>-<n>`, or `<ms>` alone, without a sequence number.
    At { ms: u64, seq: Option<u64> },
}

/// A text that is no [`StreamId`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadStreamId(pub String);

impl fmt::Display for BadStreamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}` is no stream ID", self.0)
    }
}

impl std::error::Error for BadStreamId {}

impl FromStr for StreamId {
    type Err = BadStreamId;

    /// Reads `-`, `+`, `<ms>-<n>`, or `<ms>`, each number a decimal of 64 bits, as Redis reads a
    /// stream ID.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || BadStreamId(text.to_owned());
        // `FromStr for StreamPosition` in crates/imedge-domain/src/stream.rs reads a number the same
        // way: a change of the rule changes both copies.
        let number = |part: &str| -> Result<u64, BadStreamId> {
            let part = part.trim_start();
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            part.parse().map_err(|_| bad())
        };
        match text {
            "-" => Ok(StreamId::First),
            "+" => Ok(StreamId::Last),
            _ => match text.split_once('-') {
                Some((ms, seq)) => Ok(StreamId::At {
                    ms: number(ms)?,
                    seq: Some(number(seq)?),
                }),
                None => Ok(StreamId::At {
                    ms: number(text)?,
                    seq: None,
                }),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_id_names_the_ends_or_a_position() {
        assert_eq!("-".parse(), Ok(StreamId::First));
        assert_eq!("+".parse(), Ok(StreamId::Last));
        assert_eq!(
            "05-1".parse(),
            Ok(StreamId::At {
                ms: 5,
                seq: Some(1)
            })
        );
        assert_eq!("5".parse(), Ok(StreamId::At { ms: 5, seq: None }));
        for bad in [
            "",
            " -",
            "+ ",
            "$",
            "x",
            "5-",
            "-1",
            "5-x",
            "18446744073709551616",
        ] {
            assert!(bad.parse::<StreamId>().is_err(), "{bad}");
        }
    }
}
