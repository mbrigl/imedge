//! `imedge-contract run|record --socket <path> [--var name=value]... [--cases <dir>]
//! [--methods <prefix>,...]`
//!
//! `run` asks the socket every case and reports each that differs from its recorded response;
//! it exits with 1 when one does. `record` writes the answers into the case files instead.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use imedge_contract_tests::case::{Suite, default_dir};
use imedge_contract_tests::run;
use serde_json::Value;

const USAGE: &str = "usage: imedge-contract run|record --socket <path> [--var name=value]... \
                     [--cases <dir>] [--methods <prefix>,...]";

fn main() -> ExitCode {
    match main_result() {
        Ok(code) => code,
        Err(why) => {
            eprintln!("imedge-contract: {why}");
            ExitCode::from(2)
        }
    }
}

fn main_result() -> Result<ExitCode, String> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().ok_or(USAGE)?;
    let (mut socket, mut dir, mut vars) = (None, default_dir(), BTreeMap::new());
    let mut prefixes = Vec::new();
    while let Some(arg) = args.next() {
        let value = args.next().ok_or(USAGE)?;
        match arg.as_str() {
            "--socket" => socket = Some(PathBuf::from(value)),
            "--cases" => dir = PathBuf::from(value),
            "--methods" => prefixes = value.split(',').map(str::to_owned).collect(),
            "--var" => {
                let (name, text) = value.split_once('=').ok_or(USAGE)?;
                vars.insert(name.to_owned(), Value::String(text.to_owned()));
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    let socket = socket.ok_or(USAGE)?;
    let suite = Suite::load(&dir)?.only(&prefixes);
    let outcomes = match mode.as_str() {
        "run" => run::run(&socket, &suite, &vars),
        "record" => run::record(&socket, &suite, &vars)?,
        _ => return Err(USAGE.to_owned()),
    };
    let mut failed = 0;
    for outcome in &outcomes {
        if outcome.failures.is_empty() {
            println!("ok    {}", outcome.case);
        } else {
            failed += 1;
            println!("FAIL  {}", outcome.case);
            for failure in &outcome.failures {
                println!("        {failure}");
            }
            if let Some(answer) = &outcome.answer {
                println!("        answer: {answer}");
            }
        }
    }
    println!("{} cases, {failed} failed", outcomes.len());
    Ok(if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
