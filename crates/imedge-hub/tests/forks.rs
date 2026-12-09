//! The check that the tests of the hub and of the edge node start their processes through the
//! guard of their `common/mod.rs` (docs/CONVENTIONS.md, *A test process forks while it holds
//! nothing a child keeps*): it reads every Rust source under the `tests/` of both crates and fails
//! on a process start outside the guard, naming its file and line.
//!
//! A process start is a call `.spawn()`, `.status()`, or `.output()`, without arguments, on a
//! `Command`. The check takes a receiver for a `Command` where its chain of calls begins at a
//! path ending in `Command::new(..)`, across lines too, or at a name the same file binds to one:
//! `let name = ..Command::new(..)`, or a parameter or field `name: Command`, `&mut Command`, or a
//! path ending in `Command`. The calls in the functions `spawn` and `runs` of `common/mod.rs` are
//! the guard itself and pass. A comment or a string is no code.
//!
//! What escapes it: a `Command` reached through a name bound in another file or by another type,
//! such as a renamed import or a value a function returns, and a process that the code of another
//! crate forks, such as the MariaDB server of `imedge_adapter_php_mysql::testing`.
//!
//! The one check holds both crates, since their guards have one shape; a test of the hub reads the
//! edge's tests as `crates/imedge-domain/tests/profiles.rs` reads the profiles of the workspace.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::path::{Path, PathBuf};

/// The directories of the tests the check holds, relative to the workspace.
const TREES: [&str; 2] = ["crates/imedge-hub/tests", "crates/imedge-node/tests"];

/// The file of the guard, relative to each `tests/`, and its functions that start a process.
const GUARD: (&str, [&str; 2]) = ("common/mod.rs", ["spawn", "runs"]);

/// The methods of `Command` that start a process.
const STARTS: [&str; 3] = ["spawn", "status", "output"];

/// The cases of the check: a name, the path of the file relative to `tests/`, its source, and
/// the lines of the process starts the check finds in it.
const CASES: &[(&str, &str, &str, &[usize])] = &[
    (
        "spawn-on-command-new",
        "a.rs",
        "fn f() { Command::new(\"x\").spawn().unwrap(); }",
        &[1],
    ),
    (
        "status-on-command-new",
        "a.rs",
        "fn f() { std::process::Command::new(\"x\").arg(\"y\").status(); }",
        &[1],
    ),
    (
        "output-on-command-new",
        "a.rs",
        "fn f() { let _ = Command::new(\"x\").output(); }",
        &[1],
    ),
    (
        "through-the-guard",
        "a.rs",
        "fn f() {\n    let mut c = Command::new(\"x\");\n    spawn(&mut c);\n    \
         runs(Command::new(\"x\").arg(\"-h\"));\n    output(Command::new(\"kill\"));\n    \
         common::output(&mut c);\n    Running::start(Command::new(\"x\").arg(\"y\"));\n}",
        &[],
    ),
    (
        "comment-and-string",
        "a.rs",
        "// Command::new(\"x\").spawn()\n/* c.output() /* nested */ Command::new(\"x\").status() \
         */\nfn f() {\n    let s = \"Command::new(\\\"x\\\").spawn()\";\n    \
         let r = r#\"Command::new(\"x\").output()\"#;\n    let q = '\"';\n}",
        &[],
    ),
    (
        "chain-over-lines",
        "a.rs",
        "fn f() {\n    let ran = Command::new(\"x\")\n        .arg(\"y\")\n        \
         .args([\"a\", \"b\"])\n        .output()\n        .unwrap();\n}",
        &[5],
    ),
    (
        "chain-after-a-char-and-a-lifetime",
        "a.rs",
        "fn f<'a>(s: &'a str) {\n    let q = '\"';\n    let e = '\\'';\n    \
         Command::new(s).status();\n}",
        &[4],
    ),
    (
        "local-spawn-through-the-guard",
        "a.rs",
        "impl Setup {\n    fn spawn(&self) -> Running {\n        \
         Running::start(Command::new(\"x\").arg(&self.config))\n    }\n    \
         fn go(&self) {\n        let child = self.spawn();\n    }\n}",
        &[],
    ),
    (
        "local-spawn-past-the-guard",
        "a.rs",
        "impl Setup {\n    fn spawn(&self) -> Child {\n        \
         Command::new(\"x\").arg(&self.config).spawn().unwrap()\n    }\n    \
         fn go(&self) {\n        let child = self.spawn();\n    }\n}",
        &[3],
    ),
    (
        "bound-name",
        "a.rs",
        "fn f() {\n    let mut command = Command::new(\"x\");\n    command.arg(\"y\");\n    \
         let child = command\n        .stdout(Stdio::null())\n        .spawn()\n        \
         .unwrap();\n}",
        &[6],
    ),
    (
        "bound-parameter",
        "a.rs",
        "fn run(command: &mut std::process::Command) -> bool {\n    command.output().is_ok()\n}",
        &[2],
    ),
    (
        "bound-field",
        "a.rs",
        "struct S {\n    command: Command,\n}\nimpl S {\n    fn go(&mut self) {\n        \
         self.command.status();\n    }\n}",
        &[6],
    ),
    (
        "guard-in-its-file",
        "common/mod.rs",
        "fn spawn(command: &mut Command) -> Child {\n    command.spawn().unwrap()\n}\n\
         fn runs(command: &mut Command) -> bool {\n    command.output().is_ok()\n}",
        &[],
    ),
    (
        "guard-elsewhere-in-its-file",
        "common/mod.rs",
        "fn stop(pid: u32) {\n    let _ = Command::new(\"kill\").arg(pid.to_string()).status();\n}",
        &[2],
    ),
    (
        "guard-names-in-another-file",
        "b.rs",
        "fn spawn(command: &mut Command) -> Child {\n    command.spawn().unwrap()\n}",
        &[2],
    ),
    (
        "other-receivers",
        "a.rs",
        "fn f(response: Response) {\n    let _ = response.status();\n    \
         std::thread::Builder::new().spawn(|| ()).unwrap();\n    tokio::spawn(async {});\n    \
         let _ = output.status;\n    child.wait_with_output();\n}",
        &[],
    ),
];

#[test]
fn the_check_finds_the_process_starts_of_its_cases() {
    let mut wrong = Vec::new();
    for (name, path, source, expected) in CASES {
        let found = starts(path, source);
        if found != *expected {
            wrong.push(format!("{name}: found {found:?}, expected {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_tests_of_the_hub_and_the_edge_start_their_processes_through_their_guards() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    for tree in TREES {
        let tests = workspace.join(tree);
        let mut files = Vec::new();
        sources(&tests, &mut files);
        assert!(
            files.iter().any(|f| f.ends_with(GUARD.0)),
            "the guard {tree}/{} is among the sources",
            GUARD.0
        );
        for file in files {
            let relative = file
                .strip_prefix(&tests)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let source = std::fs::read_to_string(&file).unwrap();
            for line in starts(&relative, &source) {
                found.push(format!("{tree}/{relative}:{line}"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "a process started outside the guard of tests/{} (spawn, runs, output, Running::start):\n{}",
        GUARD.0,
        found.join("\n")
    );
}

/// Every `.rs` file under `dir`.
fn sources(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, files);
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
}

/// The lines of the process starts outside the guard in `source`, the file `path` relative to
/// `tests/`.
fn starts(path: &str, source: &str) -> Vec<usize> {
    let code = code_of(source);
    let bound = bound_names(&code);
    let mut lines = Vec::new();
    for at in 0..code.len() {
        if code[at] != b'.' {
            continue;
        }
        let name_at = skip_ws(&code, at + 1);
        let (name, after) = ident_at(&code, name_at);
        if !STARTS.contains(&name.as_str()) {
            continue;
        }
        let open = skip_ws(&code, after);
        if code.get(open) != Some(&b'(') || code.get(skip_ws(&code, open + 1)) != Some(&b')') {
            continue;
        }
        if !on_command(&code, at, &bound) {
            continue;
        }
        if path == GUARD.0 && enclosing_fn(&code, at).is_some_and(|f| GUARD.1.contains(&f.as_str()))
        {
            continue;
        }
        lines.push(1 + code[..name_at].iter().filter(|&&b| b == b'\n').count());
    }
    lines
}

/// `source` with its comments and its string and character literals blanked to spaces, each
/// newline kept, so that each byte stays at its place and line.
fn code_of(source: &str) -> Vec<u8> {
    let mut code = source.as_bytes().to_vec();
    let blank = |code: &mut Vec<u8>, from: usize, to: usize| {
        for b in &mut code[from..to] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    };
    let s = source.as_bytes();
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        // A raw string begins at an `r` that ends no name, or at the `r` of `br`.
        let raw_may_begin = match i {
            0 => true,
            1 => s[0] == b'b' || !is_ident(s[0]),
            _ => !is_ident(s[i - 1]) || (s[i - 1] == b'b' && !is_ident(s[i - 2])),
        };
        let end = if rest.starts_with(b"//") {
            rest.iter()
                .position(|&b| b == b'\n')
                .map_or(s.len(), |n| i + n)
        } else if rest.starts_with(b"/*") {
            let (mut j, mut depth) = (i + 2, 1);
            while j < s.len() && depth > 0 {
                if s[j..].starts_with(b"/*") {
                    depth += 1;
                    j += 2;
                } else if s[j..].starts_with(b"*/") {
                    depth -= 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            j
        } else if raw_may_begin && (rest.starts_with(b"r\"") || rest.starts_with(b"r#")) {
            let hashes = rest[1..].iter().take_while(|&&b| b == b'#').count();
            if rest.get(1 + hashes) == Some(&b'"') {
                let close = format!("\"{}", "#".repeat(hashes)).into_bytes();
                let body = i + 2 + hashes;
                s[body..]
                    .windows(close.len())
                    .position(|w| w == close.as_slice())
                    .map_or(s.len(), |n| body + n + close.len())
            } else {
                i + 1
            }
        } else if rest[0] == b'"' {
            let mut j = i + 1;
            while j < s.len() && s[j] != b'"' {
                j += if s[j] == b'\\' { 2 } else { 1 };
            }
            j + 1
        } else if rest[0] == b'\'' {
            char_literal_end(s, i).unwrap_or(i + 1)
        } else {
            i + 1
        };
        let end = end.min(s.len());
        if end > i + 1 || rest[0] == b'"' {
            blank(&mut code, i, end);
        }
        i = end;
    }
    code
}

/// The end of the character literal that begins with the quote at `i`; none where the quote
/// begins a lifetime.
fn char_literal_end(s: &[u8], i: usize) -> Option<usize> {
    if s.get(i + 1) == Some(&b'\\') {
        let mut j = i + 3;
        while j < s.len() && s[j] != b'\'' {
            j += 1;
        }
        return Some(j + 1);
    }
    let width = std::str::from_utf8(&s[i + 1..(i + 5).min(s.len())])
        .or_else(|e| std::str::from_utf8(&s[i + 1..i + 1 + e.valid_up_to()]))
        .ok()?
        .chars()
        .next()?
        .len_utf8();
    (s.get(i + 1 + width) == Some(&b'\'')).then_some(i + 2 + width)
}

/// Whether the chain of calls whose `.` before a method is at `dot` begins at a `Command`: at a
/// path ending in `Command::new(..)`, or at a name of `bound`, a field of `self` among them.
fn on_command(code: &[u8], dot: usize, bound: &[String]) -> bool {
    let mut end = dot;
    loop {
        end = skip_ws_back(code, end);
        if end == 0 {
            return false;
        }
        let start = match code[end - 1] {
            b'?' => {
                end -= 1;
                continue;
            }
            b')' => {
                let Some(open) = matching_open(code, end - 1) else {
                    return false;
                };
                let (path, start) = path_before(code, skip_ws_back(code, open));
                if path == "Command::new" || path.ends_with("::Command::new") {
                    return true;
                }
                if path.is_empty() {
                    return false;
                }
                start
            }
            b if is_ident(b) => {
                let (path, start) = path_before(code, end);
                if bound.contains(&path) {
                    return true;
                }
                start
            }
            _ => return false,
        };
        let before = skip_ws_back(code, start);
        if before == 0 || code[before - 1] != b'.' {
            return false;
        }
        end = before - 1;
    }
}

/// The names `code` binds to a `Command`: by `let` to a `Command::new(..)`, or by a type
/// annotation `Command`, `&mut Command`, or a path ending in `Command`.
fn bound_names(code: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let text = String::from_utf8_lossy(code);
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':' || c == '='))
        .filter(|w| !w.is_empty())
        .collect();
    for (i, word) in words.iter().enumerate() {
        let is_command = |w: &str| w == "Command" || w.ends_with("::Command");
        let path_of_new = |w: &str| w == "Command::new" || w.ends_with("::Command::new");
        if *word == "let" {
            let mut j = i + 1;
            if words.get(j) == Some(&"mut") {
                j += 1;
            }
            if let (Some(name), Some(&"="), Some(value)) =
                (words.get(j), words.get(j + 1), words.get(j + 2))
                && path_of_new(value)
            {
                names.push((*name).to_owned());
            }
        }
        if let Some(name) = word.strip_suffix(':').filter(|n| !n.contains(':')) {
            let mut j = i + 1;
            if words.get(j) == Some(&"mut") {
                j += 1;
            }
            if words.get(j).is_some_and(|w| is_command(w)) {
                names.push(name.to_owned());
            }
        }
    }
    names
}

/// The name of the innermost function whose body holds `at`.
fn enclosing_fn(code: &[u8], at: usize) -> Option<String> {
    let mut frames: Vec<Option<String>> = Vec::new();
    let mut pending: Option<String> = None;
    let mut i = 0;
    while i < at {
        let b = code[i];
        if is_ident(b) && (i == 0 || !is_ident(code[i - 1])) {
            let (word, end) = ident_at(code, i);
            if word == "fn" {
                pending = Some(ident_at(code, skip_ws(code, end)).0).filter(|n| !n.is_empty());
            }
            i = end;
            continue;
        }
        match b {
            b'{' => frames.push(pending.take()),
            b'}' => {
                frames.pop();
            }
            b';' => pending = None,
            _ => {}
        }
        i += 1;
    }
    frames.into_iter().rev().flatten().next()
}

/// The path of names joined by `::` that ends just before `end`, and where it begins.
fn path_before(code: &[u8], end: usize) -> (String, usize) {
    let mut start = end;
    while start > 0 && (is_ident(code[start - 1]) || code[start - 1] == b':') {
        start -= 1;
    }
    (
        String::from_utf8_lossy(&code[start..end]).into_owned(),
        start,
    )
}

/// The `(` that the `)` at `close` closes.
fn matching_open(code: &[u8], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for i in (0..=close).rev() {
        match code[i] {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The name that begins at `at`, and where it ends.
fn ident_at(code: &[u8], at: usize) -> (String, usize) {
    let mut end = at;
    while end < code.len() && is_ident(code[end]) {
        end += 1;
    }
    (String::from_utf8_lossy(&code[at..end]).into_owned(), end)
}

fn skip_ws(code: &[u8], mut at: usize) -> usize {
    while at < code.len() && code[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

fn skip_ws_back(code: &[u8], mut end: usize) -> usize {
    while end > 0 && code[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    end
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
