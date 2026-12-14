//! rrdtool as an external program (OPS-crates-chosen-per-port §5): each command runs in a process
//! of its own, its words, as rrdtool's pipe mode splits a line ([`words`]), passed as the
//! process's arguments. The command's output is what the process prints; a failed command exits
//! with an error and an `ERROR:` line on standard error. The process runs in the data directory
//! of the store, with the configured locale and time zone, and reaches no rrdcached: the store
//! flushes the files the command reads ([`files_read`]) over its own checked connection first
//! (SEC-rrdtool-reaches-rrdcached-without-root).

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

/// The keys of the fields of a `DEF` in rrdtool 1.7.2. A first field named by one is read as that
/// key, not as `<vname>=<file>`.
const DEF_KEYS: [&str; 9] = [
    "vname", "rrd", "ds", "cf", "step", "start", "end", "reduce", "daemon",
];

/// The keys of the options that may follow the function of a `DEF`.
const DEF_OPTIONS: [&str; 4] = ["step", "start", "end", "reduce"];

/// The words of a command of one line, as [`words`] splits it.
fn line_words(command: &str) -> Result<Vec<String>, String> {
    if command.contains(['\n', '\r']) {
        return Err("a command of rrdtool is one line".into());
    }
    words(command)
}

/// The files the `DEF`s of `command` read, each once, in the order the command names them, as
/// rrdtool 1.7.2 reads them (SEC-rrdtool-reaches-rrdcached-without-root §3): a word that starts
/// with `DEF:` parts its fields at each `:` that no `\` precedes; its first field is
/// `<vname>=<file>`, with `\:` in the file read as `:` and no other `\` in it, the second and
/// the third hold no `=`, and each further one is an option of [`DEF_OPTIONS`].
///
/// # Errors
/// Where the command is no line of words, or a `DEF` takes another form, whose file rrdtool may
/// read elsewhere than the form says.
pub fn files_read(command: &str) -> Result<Vec<String>, String> {
    let mut files: Vec<String> = Vec::new();
    for word in line_words(command)? {
        let Some(definition) = word.strip_prefix("DEF:") else {
            continue;
        };
        let refused = || {
            format!(
                "ERROR: `{word}` is no DEF:<vname>=<file>:<ds>:<CF> with the options step, \
                 start, end, and reduce alone"
            )
        };
        let fields = def_fields(definition);
        let (name, file) = fields[0].split_once('=').ok_or_else(refused)?;
        let plain = fields.len() >= 3
            && !DEF_KEYS.contains(&name)
            && !fields[1].contains('=')
            && !fields[2].contains('=')
            && fields[3..].iter().all(|field| {
                field
                    .split_once('=')
                    .is_some_and(|(key, _)| DEF_OPTIONS.contains(&key))
            });
        if !plain {
            return Err(refused());
        }
        let file = file.replace("\\:", ":");
        // rrdcached reads `\X` of a command as `X`, rrdtool a `\` of a file as it stands: the
        // flush would name another file than rrdtool reads.
        if file.contains('\\') {
            return Err(format!(
                "ERROR: `{word}` names a file with a `\\`, which the node cannot flush"
            ));
        }
        if !files.contains(&file) {
            files.push(file);
        }
    }
    Ok(files)
}

/// The fields of a `DEF` after `DEF:`, parted at each `:` that no `\` precedes.
fn def_fields(definition: &str) -> Vec<&str> {
    let mut fields = Vec::new();
    let mut start = 0;
    let mut previous = None;
    for (at, c) in definition.char_indices() {
        if c == ':' && previous != Some('\\') {
            fields.push(&definition[start..at]);
            start = at + 1;
        }
        previous = Some(c);
    }
    fields.push(&definition[start..]);
    fields
}

impl Rrdtool {
    /// Runs one command in the data directory, with the [`words`] of `command` as rrdtool's
    /// arguments. rrdtool gets no address of an rrdcached: `RRDCACHED_ADDRESS` is removed from
    /// what it inherits (SEC-rrdtool-reaches-rrdcached-without-root §1).
    pub fn run(&self, command: &str, data: &Path) -> Result<RrdtoolOutput, Failure> {
        let words = line_words(command).map_err(Failure)?;
        let began = Instant::now();
        let mut process = Command::new(&self.program);
        process
            .args(&words)
            .current_dir(data)
            .env("LC_ALL", &self.locale)
            .env_remove("RRDCACHED_ADDRESS")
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

    // SEC-rrdtool-reaches-rrdcached-without-root §3, the maintainer's decision D53 of 2026-12-14:
    // the store flushes the files a command reads before rrdtool reads them itself, so the files
    // named are those rrdtool 1.7.2 reads, and a DEF in a form whose file rrdtool may take from
    // another field is refused (each form probed against rrdtool 1.7.2).
    // Verifies: SEC-rrdtool-reaches-rrdcached-without-root
    #[test]
    fn the_files_a_command_reads_are_those_rrdtool_reads() {
        let read = |command: &str| files_read(command).unwrap();
        assert_eq!(
            read("xport DEF:a=x/y.rrd:ds:AVERAGE XPORT:a CDEF:b=a,2,* DEF:c=x/y.rrd:ds:MAX"),
            ["x/y.rrd"]
        );
        assert_eq!(
            read("graph - DEF:a='x\\:y.rrd':ds:AVERAGE DEF:b=q\\:r\\:s.rrd:ds:AVERAGE"),
            ["x:y.rrd", "q:r:s.rrd"]
        );
        assert_eq!(
            read(
                "xport DEF:a=x.rrd:ds:AVERAGE:step=60:start=1:end=2:reduce=MAX DEF:b=r=s.rrd:d:MIN"
            ),
            ["x.rrd", "r=s.rrd"]
        );
        assert!(read("graph - --start 1 VDEF:a=b,MAXIMUM").is_empty());
        for refused in [
            "xport DEF:a=x.rrd:ds:AVERAGE:rrd=other.rrd",
            "xport DEF:vname=a:rrd=other.rrd:ds=d:cf=AVERAGE",
            "xport DEF:rrd=x.rrd:a=other.rrd:ds:AVERAGE",
            "xport DEF:a=x.rrd:ds=d:cf=AVERAGE",
            "xport DEF:a=x.rrd:ds=d:AVERAGE",
            "xport DEF:a=x.rrd:d:cf=AVERAGE",
            "xport DEF:vname=a:x.rrd:AVERAGE",
            "xport DEF:rrd=x.rrd:ds:AVERAGE",
            "xport DEF:a=x.rrd:ds:AVERAGE:",
            "xport DEF:a=x.rrd:ds:AVERAGE:file=y",
            "xport DEF:a:x=y.rrd:ds:AVERAGE",
            "xport DEF:a=x.rrd:ds",
            "xport DEF:a=x.rrd\\:ds:AVERAGE",
            "xport DEF:a=x.rrd:ds:AVERAGE\nFLUSHALL",
            "xport DEF:a=q\\\\:r.rrd:ds:AVERAGE",
            "xport DEF:a=a\\b.rrd:ds:AVERAGE",
            "xport DEF:a=a\\ b.rrd:ds:AVERAGE",
        ] {
            assert!(files_read(refused).is_err(), "{refused}");
        }
    }
}
