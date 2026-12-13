//! A client of the rrdcached protocol, written in this project (OPS-crates-chosen-per-port §5):
//! one command per line, and an answer whose first line starts with a count. A negative count
//! is an error with its message; otherwise the count of lines that follow.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

/// How long the client waits for an answer.
const TIMEOUT: Duration = Duration::from_secs(60);
/// The most bytes of a line of an answer, its end of line included. rrdcached answers with a
/// count and a message, or with a file name or a statistic per line.
const LINE_AT_MOST: usize = 64 * 1024;

/// What rrdcached answered to a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The status line's message and the lines that followed it.
    Ok { message: String, lines: Vec<String> },
    /// The error message.
    Refused(String),
}

/// One connection to rrdcached on its Unix socket.
pub struct RrdCached {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl RrdCached {
    /// A connection to the rrdcached on `socket`. Where `served_by` names the process of an
    /// rrdcached the node started, the connection is refused before its first command unless
    /// that process is the peer of the socket ([`RrdCached::served_by`]).
    pub fn connect(socket: &Path, served_by: Option<u32>) -> io::Result<Self> {
        let client = RrdCached::open(socket)?;
        match served_by {
            Some(pid) => client.served_by(socket, pid),
            None => Ok(client),
        }
    }

    /// A connection to whatever listens on `socket`, not checked yet.
    pub(crate) fn open(socket: &Path) -> io::Result<Self> {
        let stream = UnixStream::connect(socket)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        Ok(RrdCached {
            reader: BufReader::new(stream.try_clone()?),
            writer: stream,
        })
    }

    /// The connection, where the peer of `socket` is the process `pid`, the rrdcached the node
    /// started; refused otherwise, before a command was sent
    /// (SEC-root-checks-helper-peers). The kernel took the peer's process when it
    /// listened (`SO_PEERCRED`), so a socket that another process put in place of rrdcached's
    /// names that process.
    ///
    /// # Errors
    /// `PermissionDenied`, naming both processes, where the peer is another process.
    pub(crate) fn served_by(self, socket: &Path, pid: u32) -> io::Result<Self> {
        let peer =
            nix::sys::socket::getsockopt(&self.writer, nix::sys::socket::sockopt::PeerCredentials)
                .map_err(io::Error::from)?
                .pid();
        if i64::from(peer) == i64::from(pid) {
            return Ok(self);
        }
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "the process {peer} listens on {}, not the rrdcached {pid} the node started; the \
                 node sends it nothing",
                socket.display()
            ),
        ))
    }

    /// Sends one command and reads its answer.
    pub fn command(&mut self, line: &str) -> io::Result<Answer> {
        check_line(line)?;
        self.writer.write_all(format!("{line}\n").as_bytes())?;
        self.answer()
    }

    /// Sends the commands as one batch. Returns the commands rrdcached refused, by their index
    /// in `lines`, with its message.
    pub fn batch(&mut self, lines: &[String]) -> io::Result<Vec<(usize, String)>> {
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        for line in lines {
            check_line(line)?;
        }
        if let Answer::Refused(why) = self.command("BATCH")? {
            return Err(io::Error::other(format!("BATCH: {why}")));
        }
        let mut body = String::with_capacity(lines.iter().map(|l| l.len() + 1).sum::<usize>() + 2);
        for line in lines {
            body.push_str(line);
            body.push('\n');
        }
        body.push_str(".\n");
        self.writer.write_all(body.as_bytes())?;
        match self.answer()? {
            Answer::Ok { lines: errors, .. } => errors
                .iter()
                .map(|error| {
                    let (number, message) = error.split_once(' ').unwrap_or((error, ""));
                    let number: usize = number.parse().map_err(|_| bad(error))?;
                    // rrdcached counts the commands of a batch from 1.
                    Ok((number.saturating_sub(1), message.to_owned()))
                })
                .collect(),
            Answer::Refused(why) => Err(io::Error::other(format!("BATCH: {why}"))),
        }
    }

    fn answer(&mut self) -> io::Result<Answer> {
        let status = self.line()?;
        let (count, message) = status.split_once(' ').unwrap_or((&status, ""));
        let count: i64 = count.parse().map_err(|_| bad(&status))?;
        if count < 0 {
            return Ok(Answer::Refused(message.to_owned()));
        }
        let lines = (0..count).map(|_| self.line()).collect::<io::Result<_>>()?;
        Ok(Answer::Ok {
            message: message.to_owned(),
            lines,
        })
    }

    fn line(&mut self) -> io::Result<String> {
        read_line(&mut self.reader)
    }
}

/// Reads one line of an answer, of at most [`LINE_AT_MOST`] bytes, without its end of line.
fn read_line(reader: &mut impl BufRead) -> io::Result<String> {
    let mut line = String::new();
    #[allow(
        clippy::disallowed_methods,
        reason = "bounded by LINE_AT_MOST through take"
    )]
    let read = reader
        .by_ref()
        .take(LINE_AT_MOST as u64)
        .read_line(&mut line)?;
    if read == LINE_AT_MOST && !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("rrdcached answered a line longer than {LINE_AT_MOST} bytes"),
        ));
    }
    if read == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "rrdcached closed the connection",
        ));
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

fn check_line(line: &str) -> io::Result<()> {
    if line.contains(['\n', '\r']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a command of rrdcached is one line",
        ));
    }
    Ok(())
}

fn bad(line: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("rrdcached answered `{line}`"),
    )
}

/// A file name as rrdcached reads it in a command: a space is escaped.
pub fn escape(filename: &str) -> String {
    filename.replace(' ', "\\ ")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Revision 2026-11-26, ticket 04: a line of an answer holds LINE_AT_MOST bytes at most, its
    // end of line included; one byte more is refused, not read on.
    #[test]
    fn a_line_of_an_answer_is_bounded() {
        let at_most = format!("{}\n", "a".repeat(LINE_AT_MOST - 1));
        assert_eq!(
            read_line(&mut at_most.as_bytes()).unwrap(),
            "a".repeat(LINE_AT_MOST - 1)
        );
        let beyond = format!("{}\n", "a".repeat(LINE_AT_MOST));
        let error = read_line(&mut beyond.as_bytes()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
    }
}
