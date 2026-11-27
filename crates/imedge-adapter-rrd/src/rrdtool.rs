//! rrdtool as an external program (OPS-crates-chosen-per-port §5): each command runs in a process
//! of its own, its words, as rrdtool's pipe mode splits a line ([`words`]), passed as the
//! process's arguments. The command's output is what the process prints; a failed command exits
//! with an error and an `ERROR:` line on standard error. The process runs in the data directory
//! of the store, with the configured locale and time zone, and asks the store's rrdcached to
//! write a file before reading it.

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

/// The words of a command line as rrdtool's pipe mode splits it (`CreateArgs` of `rrd_tool.c`,
/// each rule checked against `rrdtool -` 1.7.2), which the commands of Icinga Web 2 and the PHP
/// node are written for. [`Rrdtool::run`] passes these words as rrdtool's arguments, and the
/// confinement of the store judges the same words, so both agree whatever rrdtool is installed:
///
/// - the ends of the line lose every byte up to a blank (0x20); the pipe mode of x86-64 also
///   drops bytes beyond ASCII there (C's signed `char`), the node keeps them;
/// - a blank alone parts words; a tab or another control character belongs to its word;
/// - `'` or `"` opens a quote that only the same quote closes; blanks and the other quote within
///   it are text, and a quote may open within a word or make an empty one;
/// - a backslash escapes nothing.
///
/// # Errors
/// Where the line holds no words rrdtool could take: a quote left open, which its pipe mode
/// refuses, or a NUL, which no argument of a process holds.
pub fn words(command: &str) -> Result<Vec<String>, String> {
    if command.contains('\0') {
        return Err("ERROR: a command of rrdtool holds no NUL".into());
    }
    let line = command.trim_matches(|c: char| c <= ' ');
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in line.chars() {
        match (c, quote) {
            (' ', None) => words.extend(word.take()),
            ('\'' | '"', None) => {
                word.get_or_insert_with(String::new);
                quote = Some(c);
            }
            (_, Some(open)) if c == open => quote = None,
            _ => word.get_or_insert_with(String::new).push(c),
        }
    }
    if quote.is_some() {
        return Err("ERROR: creating arguments: a quote is left open".into());
    }
    words.extend(word);
    Ok(words)
}

/// Why a command failed: rrdtool's `ERROR:` line, or why it did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl Rrdtool {
    /// Runs one command in the data directory, with rrdcached at `socket`, with the [`words`]
    /// of `command` as rrdtool's arguments.
    pub fn run(&self, command: &str, data: &Path, socket: &Path) -> Result<RrdtoolOutput, Failure> {
        if command.contains(['\n', '\r']) {
            return Err(Failure("a command of rrdtool is one line".into()));
        }
        let words = words(command).map_err(Failure)?;
        let began = Instant::now();
        let mut process = Command::new(&self.program);
        process
            .args(&words)
            .current_dir(data)
            .env("LC_ALL", &self.locale)
            .env("RRDCACHED_ADDRESS", format!("unix:{}", socket.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(zone) = &self.timezone {
            process.env("TZ", zone);
        }
        let output = process
            .output()
            .map_err(|e| Failure(format!("cannot run {}: {e}", self.program.display())))?;
        let seconds = began.elapsed().as_secs_f64();
        outcome(
            output.status.success(),
            output.stdout,
            &output.stderr,
            seconds,
        )
    }
}

/// What a command printed where it succeeded, or its error: the first `ERROR:` line of what it
/// printed on standard error.
fn outcome(
    succeeded: bool,
    stdout: Vec<u8>,
    stderr: &[u8],
    seconds: f64,
) -> Result<RrdtoolOutput, Failure> {
    if succeeded {
        return Ok(RrdtoolOutput {
            output: stdout,
            seconds,
        });
    }
    let text = String::from_utf8_lossy(stderr);
    let error = text.lines().find(|l| l.starts_with("ERROR: ")).map_or_else(
        || format!("rrdtool answered `{}`", text.trim()),
        str::to_owned,
    );
    Err(Failure(error))
}

/// Quotes a file or data source name for a command line that [`words`] splits: in single quotes,
/// with `:` escaped for the field it stands in. A quoted word cannot hold a `'`, so a name with
/// one is refused.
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
    fn the_output_is_what_succeeded_and_an_error_line_is_the_failure() {
        let ok = outcome(true, b"0 avg 3.0000\n".to_vec(), b"", 0.5).unwrap();
        assert_eq!(ok.output, b"0 avg 3.0000\n");
        let error = outcome(false, Vec::new(), b"ERROR: maxrows below 10 rows\n", 0.0);
        assert_eq!(
            error.unwrap_err(),
            Failure("ERROR: maxrows below 10 rows".into())
        );
        assert!(outcome(false, b"x".to_vec(), b"", 0.0).is_err());
    }

    #[test]
    fn names_are_quoted_for_rrdtool() {
        assert_eq!(quote("ab/cd.rrd").unwrap(), "'ab/cd.rrd'");
        assert_eq!(quote("a:b").unwrap(), r"'a\:b'");
        assert!(quote("a'b").is_err());
    }
}
