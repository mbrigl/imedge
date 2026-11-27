//! `imedge-contract run|record --socket <path> [--var name=value]... [--cases <dir>]
//! [--methods <prefix>,...] [--php] [--targeted]`
//!
//! `run` asks the socket every case and reports each that differs from its recorded response;
//! it exits with 1 when one does. With `--php` the socket is a PHP node's: a case with a
//! deviation expects the PHP node's response the deviation records, and is reported as
//! `deviates` where it gets it. With `--targeted` only the cases whose request names a target
//! run, for a socket that passes them on to the node under test, such as a hub's. `record`
//! writes the answers into the case files instead.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use imedge_contract_tests::case::{Suite, default_dir};
use imedge_contract_tests::run;
use serde_json::Value;

const USAGE: &str = "usage: imedge-contract run|record --socket <path> [--var name=value]... \
                     [--cases <dir>] [--methods <prefix>,...] [--php] [--targeted]";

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
    let (mut prefixes, mut against) = (Vec::new(), run::Against::Correct);
    let mut targeted = false;
    while let Some(arg) = args.next() {
        if arg == "--php" {
            against = run::Against::Php;
            continue;
        }
        if arg == "--targeted" {
            targeted = true;
            continue;
        }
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
    let mut suite = Suite::load(&dir)?.only(&prefixes);
    if targeted {
        suite = suite.targeted();
    }
    let outcomes = match mode.as_str() {
        "run" => run::run_at(&socket, &suite, &vars, run::now(), against),
        "record" => run::record(&socket, &suite, &vars)?,
        _ => return Err(USAGE.to_owned()),
    };
    let (mut failed, mut deviating) = (0, 0);
    for outcome in &outcomes {
        if outcome.deviates {
            deviating += 1;
            println!("deviates {}", outcome.case);
        } else if outcome.failures.is_empty() {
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
    println!(
        "{} cases, {failed} failed, {deviating} deviate as recorded",
        outcomes.len()
    );
    Ok(if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
