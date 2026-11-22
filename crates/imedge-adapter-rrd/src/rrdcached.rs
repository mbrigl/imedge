//! A client of the rrdcached protocol, written in this project (OPS-crates-chosen-per-port §5):
//! one command per line, and an answer whose first line starts with a count. A negative count
//! is an error with its message; otherwise the count of lines that follow.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

/// How long the client waits for an answer.
const TIMEOUT: Duration = Duration::from_secs(60);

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
    pub fn connect(socket: &Path) -> io::Result<Self> {
        let stream = UnixStream::connect(socket)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        Ok(RrdCached {
            reader: BufReader::new(stream.try_clone()?),
            writer: stream,
        })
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
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "rrdcached closed the connection",
            ));
        }
        Ok(line.trim_end_matches(['\r', '\n']).to_owned())
    }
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
