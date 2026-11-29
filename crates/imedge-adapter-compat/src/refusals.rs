//! The refusals for the allowed networks, told to the log at a bounded rate, as `KnownTargets`
//! tells a target outside them once: a client that calls in a loop, over the local socket or a
//! peer link, would otherwise write thousands of lines a second, and journald's rate limit per
//! unit would drop the node's other lines with them.
//!
//! - A refusal is told once per key, its method, its link, and its reason, within
//!   [`REFUSALS_TOLD_FOR`]. The reason names the address where the call has one. The first line
//!   of a key after its window says how many of it the node left out.
//! - Within a window of [`REFUSALS_TOLD_FOR`], which opens with the first line after the last
//!   window closed, at most [`REFUSAL_LINES_PER_LINK_AT_MOST`] lines go to the log for one link,
//!   the local socket counted as a link, and at most [`REFUSAL_LINES_AT_MOST`] over all links. A
//!   refusal left out over either cap counts there, not for its key, and starts no window of its
//!   key, so the key is told with the first line it gets in a later window. The first line told
//!   after it says how many the node left out over the caps.
//! - So one link cannot hide another: a link's first refusal within a window is told, with its
//!   link and its reason, unless refusals of at least `REFUSAL_LINES_AT_MOST /
//!   REFUSAL_LINES_PER_LINK_AT_MOST` (10) other links were told in that window before it.
//! - A refusal that another node answered to a call the node forwarded to it counts toward the
//!   share of that node's link (`crate::link_of`), not of the link the call came over, and its
//!   line names both. So a node certificate takes one share, whether its holder calls the node or
//!   answers the calls forwarded to it. A request a hub passes on carries no word of the peer it
//!   came from, so its refusal counts toward the hub's link: one peer behind a hub can take the
//!   hub's share. A hub on the route to a target can also answer in place of the targets behind
//!   it, and so take the share of each.
//! - The node remembers at most [`REFUSALS_REMEMBERED_AT_MOST`] keys, the oldest forgotten first,
//!   with the count left out of each; that count goes with its key. A refusal of a forgotten key
//!   is told again, within the caps. It remembers the links told in the open window, at most
//!   [`REFUSAL_LINES_AT_MOST`], since each took a line.
//! - Each part of a line, the method, the link, and the reason, is cut to
//!   [`REFUSAL_PART_BYTES_AT_MOST`] bytes, its control characters, backslashes, separators of
//!   lines, and controls of the direction of text escaped: the reason of a call the node
//!   forwarded is a peer's free text of up to a frame, 64 MiB, and the method of a call over the
//!   local socket takes up to 16 MiB, while a line of the node's own refusal takes some 120
//!   bytes. A key's line takes at most 843 bytes, 50 of them for the node that answered a
//!   forwarded call, and the key 48 more, so the keys and the links of a window hold at most
//!   937,380 bytes by their capacities, under 920 KiB: the test
//!   `refusals_with_reasons_of_mebibytes_are_remembered_in_bounded_bytes` measures it with
//!   methods of 16 MiB, reasons of 4 MiB, forwarded calls, and a full window of long links.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use imedge_app::sync::lock;
use imedge_wire::jsonrpc::{Request, Response};
use uuid::Uuid;

/// How long a key of a refusal stays told, and how long a window of the caps lasts.
pub const REFUSALS_TOLD_FOR: Duration = Duration::from_secs(60);

/// The most refusal lines the node writes within a window of [`REFUSALS_TOLD_FOR`]; journald
/// lets a unit write 10,000 messages in 30 s by default.
pub const REFUSAL_LINES_AT_MOST: usize = 100;

/// The most refusal lines of one link within a window of [`REFUSALS_TOLD_FOR`], so that ten
/// links take the lines of [`REFUSAL_LINES_AT_MOST`] and one link alone a tenth of them.
pub const REFUSAL_LINES_PER_LINK_AT_MOST: usize = 10;

/// The most keys of refusals the node remembers at once; beyond, the oldest goes first.
pub const REFUSALS_REMEMBERED_AT_MOST: usize = 1024;

/// The most bytes of a part of a refusal line, the method, the link, or the reason, escaped;
/// a longer part is cut on a character and ends in `…`.
pub const REFUSAL_PART_BYTES_AT_MOST: usize = 256;

/// The refusals told to the log, shared by the local socket and the peer links.
pub(crate) struct Refusals {
    held: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    /// The keys remembered, by the time they were last told, or left out over the caps, oldest
    /// first.
    keys: VecDeque<Key>,
    window: Option<Window>,
    /// The refusals left out over the caps since the last line.
    over_cap: u64,
}

/// A window of the caps.
struct Window {
    opened: Instant,
    /// The lines told within the window.
    lines: usize,
    /// Each link told within the window, as `bounded` gives it, with its lines.
    links: Vec<(String, usize)>,
}

struct Key {
    /// The line of the refusal without its counts: its method, its link, and its reason.
    line: String,
    /// When the key was last told; `None` for a key the caps left out ever since the node
    /// remembers it.
    told: Option<Instant>,
    left_out: u64,
}

/// `text` with each character escaped that would garble the line, cut on a character to at most
/// [`REFUSAL_PART_BYTES_AT_MOST`] bytes, and then ending in `…`.
pub(crate) fn bounded(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let mut piece = [0u8; 4];
        let escaped;
        let piece: &str = if garbles(c) {
            escaped = c.escape_debug().to_string();
            &escaped
        } else {
            c.encode_utf8(&mut piece)
        };
        if out.len().saturating_add(piece.len()) > REFUSAL_PART_BYTES_AT_MOST {
            out.push('…');
            break;
        }
        out.push_str(piece);
    }
    out
}

/// Whether `c` is escaped in a line of the log: a control character, which could end the line or
/// move a terminal's cursor; a backslash, so that an escape in the line reads apart from the
/// same text in a part; a separator of lines or paragraphs; or a control of the direction of
/// text, which could reorder what a terminal shows.
fn garbles(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\\'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
}

impl Refusals {
    pub(crate) fn new() -> Self {
        Refusals {
            held: Mutex::new(Held::default()),
        }
    }

    /// The line of the log for `response` at `now`, where it refuses a call outside the allowed
    /// networks and is told; `None` for another response and for a refusal left out. A refusal
    /// the node `by` answered to a call forwarded to it counts toward the share of that node's
    /// link, one that the node answered itself toward the share of `link`.
    pub(crate) fn line(
        &self,
        request: &Request,
        link: &str,
        by: Option<Uuid>,
        response: &Response,
        now: Instant,
    ) -> Option<String> {
        let line = crate::refusal(request, link, by, response)?;
        let share = by.map_or_else(|| bounded(link), crate::link_of);
        lock(&self.held).tell(share, line, now)
    }

    /// The keys remembered, oldest first.
    #[cfg(test)]
    pub(crate) fn remembered(&self) -> Vec<String> {
        lock(&self.held)
            .keys
            .iter()
            .map(|k| k.line.clone())
            .collect()
    }

    /// The bytes the remembered keys and the links of the open window hold, with their places.
    #[cfg(test)]
    pub(crate) fn remembered_bytes(&self) -> usize {
        use std::mem::size_of;
        let held = lock(&self.held);
        let keys = held.keys.capacity() * size_of::<Key>()
            + held.keys.iter().map(|k| k.line.capacity()).sum::<usize>();
        let links = held.window.as_ref().map_or(0, |w| {
            w.links.capacity() * size_of::<(String, usize)>()
                + w.links.iter().map(|(l, _)| l.capacity()).sum::<usize>()
        });
        keys + links
    }
}

impl Held {
    fn tell(&mut self, link: String, line: String, now: Instant) -> Option<String> {
        let found = self.keys.iter().position(|k| k.line == line);
        if let Some(key) = found.and_then(|at| self.keys.get_mut(at))
            && key
                .told
                .is_some_and(|told| now.saturating_duration_since(told) < REFUSALS_TOLD_FOR)
        {
            // A key left out keeps its place: its age counts from when it was told.
            key.left_out = key.left_out.saturating_add(1);
            return None;
        }
        let mut key = found
            .and_then(|at| self.keys.remove(at))
            .unwrap_or_else(|| {
                let mut line = line;
                line.shrink_to_fit();
                Key {
                    line,
                    told: None,
                    left_out: 0,
                }
            });
        if self
            .window
            .as_ref()
            .is_some_and(|w| now.saturating_duration_since(w.opened) >= REFUSALS_TOLD_FOR)
        {
            self.window = None;
        }
        let window = self.window.get_or_insert_with(|| Window {
            opened: now,
            lines: 0,
            links: Vec::new(),
        });
        let of_link = window.links.iter_mut().find(|(l, _)| *l == link);
        let link_lines = of_link.as_ref().map_or(0, |(_, lines)| *lines);
        let told = if window.lines < REFUSAL_LINES_AT_MOST
            && link_lines < REFUSAL_LINES_PER_LINK_AT_MOST
        {
            match of_link {
                Some((_, lines)) => *lines = lines.saturating_add(1),
                None => {
                    let mut link = link;
                    link.shrink_to_fit();
                    window.links.push((link, 1));
                }
            }
            window.lines = window.lines.saturating_add(1);
            let mut told = key.line.clone();
            if key.left_out > 0 {
                told.push_str(&format!(" ({} like it left out)", key.left_out));
            }
            if self.over_cap > 0 {
                let refusals = if self.over_cap == 1 {
                    "refusal"
                } else {
                    "refusals"
                };
                told.push_str(&format!(
                    " ({} {refusals} left out over the caps of {REFUSAL_LINES_PER_LINK_AT_MOST} \
                     lines a link and {REFUSAL_LINES_AT_MOST} lines in {} s)",
                    self.over_cap,
                    REFUSALS_TOLD_FOR.as_secs()
                ));
            }
            key.left_out = 0;
            key.told = Some(now);
            self.over_cap = 0;
            Some(told)
        } else {
            self.over_cap = self.over_cap.saturating_add(1);
            None
        };
        while self.keys.len() >= REFUSALS_REMEMBERED_AT_MOST {
            self.keys.pop_front();
        }
        self.keys.push_back(key);
        told
    }
}
