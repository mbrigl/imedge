//! rrdtool as an external program (OPS-crates-chosen-per-port §5): each command runs in a process
//! of its own in rrdtool's pipe mode (`rrdtool -`), which reads the command as rrdtool's own
//! shell does and answers with what the command printed and a closing `OK` line, or with an
//! `ERROR:` line. The process runs in the data directory of the store, with the configured
//! locale and time zone, and asks the store's rrdcached to write a file before reading it.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use imedge_app::management::RrdtoolOutput;

/// How rrdtool runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rrdtool {
    pub program: PathBuf,
    /// `LC_ALL` of the process.
    pub locale: String,
    /// `TZ` of the process; the node's own where it is `None`.
    pub timezone: Option<String>,
}

/// Why a command failed: rrdtool's `ERROR:` line, or why it did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl Rrdtool {
    /// Runs one command in the data directory, with rrdcached at `socket`.
    pub fn run(&self, command: &str, data: &Path, socket: &Path) -> Result<RrdtoolOutput, Failure> {
        if command.contains(['\n', '\r']) {
            return Err(Failure("a command of rrdtool is one line".into()));
        }
        let began = Instant::now();
        let mut process = Command::new(&self.program);
        process
            .arg("-")
            .current_dir(data)
            .env("LC_ALL", &self.locale)
            .env("RRDCACHED_ADDRESS", format!("unix:{}", socket.display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(zone) = &self.timezone {
            process.env("TZ", zone);
        }
        let output = (|| -> io::Result<_> {
            let mut child = process.spawn()?;
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| io::Error::other("no stdin"))?;
            stdin.write_all(command.as_bytes())?;
            stdin.write_all(b"\n")?;
            drop(stdin);
            child.wait_with_output()
        })()
        .map_err(|e| Failure(format!("cannot run {}: {e}", self.program.display())))?;
        let seconds = began.elapsed().as_secs_f64();
        parse(output.stdout, seconds)
    }
}

/// Splits rrdtool's answer into what the command printed, or its error.
fn parse(mut stdout: Vec<u8>, seconds: f64) -> Result<RrdtoolOutput, Failure> {
    let body_end = stdout.len().saturating_sub(1);
    let last_start = stdout[..body_end]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    if stdout[last_start..].starts_with(b"OK ") && stdout.ends_with(b"\n") {
        stdout.truncate(last_start);
        return Ok(RrdtoolOutput {
            output: stdout,
            seconds,
        });
    }
    let text = String::from_utf8_lossy(&stdout);
    let error = text.lines().find(|l| l.starts_with("ERROR: ")).map_or_else(
        || format!("rrdtool answered `{}`", text.trim()),
        str::to_owned,
    );
    Err(Failure(error))
}

/// Quotes a file or data source name for rrdtool's pipe mode: in single quotes, with `:`
/// escaped for the field it stands in. A quoted word of rrdtool's pipe mode cannot hold a `'`,
/// so a name with one is refused.
pub fn quote(text: &str) -> Result<String, String> {
    if text.contains(['\'', '\n', '\r']) {
        return Err(format!("ERROR: rrdtool cannot read the name {text:?}"));
    }
    Ok(format!("'{}'", text.replace(':', "\\:")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_closing_line_is_cut_and_an_error_line_is_the_failure() {
        let ok = parse(b"0 avg 3.0000\nOK u:0.00 s:0.01 r:0.00\n".to_vec(), 0.5).unwrap();
        assert_eq!(ok.output, b"0 avg 3.0000\n");
        let empty = parse(b"OK u:0.00 s:0.00 r:0.00\n".to_vec(), 0.0).unwrap();
        assert!(empty.output.is_empty());
        let error = parse(b"ERROR: maxrows below 10 rows\n".to_vec(), 0.0).unwrap_err();
        assert_eq!(error, Failure("ERROR: maxrows below 10 rows".into()));
        assert!(parse(Vec::new(), 0.0).is_err());
    }

    #[test]
    fn names_are_quoted_for_rrdtool() {
        assert_eq!(quote("ab/cd.rrd").unwrap(), "'ab/cd.rrd'");
        assert_eq!(quote("a:b").unwrap(), r"'a\:b'");
        assert!(quote("a'b").is_err());
    }
}
