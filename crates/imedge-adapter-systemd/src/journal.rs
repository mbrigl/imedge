use std::io::{self, Write};
use std::sync::Mutex;

use imedge_app::ports::EventSink;
use imedge_domain::Event;

/// Events and failed polls as lines to the journal. systemd reads the standard error of the
/// service into the journal, and the prefix `<n>` of sd-daemon(3) sets the priority of a line.
pub struct JournalEvents<W: Write + Send> {
    out: Mutex<W>,
}

impl JournalEvents<io::Stderr> {
    pub fn stderr() -> Self {
        Self::new(io::stderr())
    }
}

impl<W: Write + Send> JournalEvents<W> {
    pub fn new(out: W) -> Self {
        Self {
            out: Mutex::new(out),
        }
    }

    fn line(&self, text: &str) {
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        // The journal is the last resort of a report; a failure to write it has no other place.
        let _ = writeln!(out, "{text}");
    }

    /// The writer, for a test to read back.
    pub fn into_inner(self) -> W {
        self.out.into_inner().unwrap_or_else(|e| e.into_inner())
    }
}

impl<W: Write + Send> EventSink for JournalEvents<W> {
    fn emit(&self, event: &Event) {
        self.line(&format!(
            "<5>scenario {}: {} of {} changed from {} to {}",
            event.scenario, event.field, event.target, event.previous, event.value
        ));
    }

    fn poll_failed(&self, scenario: &str, error: &io::Error) {
        self.line(&format!("<4>scenario {scenario}: the poll failed: {error}"));
    }

    fn slot_caught_up(&self, scenario: &str, slot: usize, skipped: u64) {
        self.line(&format!(
            "<5>scenario {scenario}: the polls of slot {slot} end within the interval again, \
             after {skipped} skipped"
        ));
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    #[test]
    fn an_event_is_a_notice_and_a_failed_poll_a_warning() {
        let journal = JournalEvents::new(Vec::new());
        journal.emit(&Event {
            scenario: "ssh".into(),
            target: "192.0.2.1:22".parse().unwrap(),
            field: "reachable".into(),
            previous: 1.0,
            value: 0.0,
            timestamp: SystemTime::UNIX_EPOCH,
        });
        journal.poll_failed("ping", &io::Error::other("no socket"));
        journal.slot_caught_up("ping", 3, 7);
        assert_eq!(
            String::from_utf8(journal.into_inner()).unwrap(),
            "<5>scenario ssh: reachable of 192.0.2.1:22 changed from 1 to 0\n\
             <4>scenario ping: the poll failed: no socket\n\
             <5>scenario ping: the polls of slot 3 end within the interval again, after 7 \
             skipped\n"
        );
    }
}
