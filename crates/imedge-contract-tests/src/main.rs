//! `imedge-contract run|record --socket <path> [--var name=value]... [--cases <dir>]
//! [--methods <prefix>,...] [--php] [--targeted]`
//!
//! `run` asks the socket every case and reports each that differs from its recorded response;
//! it exits with 1 when one does. With `--php` the socket is a PHP node's: a case with a
//! deviation expects the PHP node's response the deviation records, and is reported as
//! `deviates` where it gets it. With `--targeted` only the cases whose request names a target
//! run, for a socket that passes them on to the node under test, such as a hub's. `record`
//! writes the answers into the case files instead.
//!
//! A case that names a fixture variable the run does not set, one that no `--var` gives and no
//! case captures, is skipped: the run reports it as `skip`, with the variable on the line below,
//! and counts it in the summary. A skipped case fails no run, so the exit status stays 0 where
//! no case failed; a run that sets every variable skips none. A `--var` whose name no case of
//! the whole suite names stops the program with an error before any request.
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
    let suite = Suite::load(&dir)?;
    run::refuse_unknown_variables(&suite, &vars)?;
    let mut suite = suite.only(&prefixes);
    if targeted {
        suite = suite.targeted();
    }
    let outcomes = match mode.as_str() {
        "run" => run::run_with(
            &socket,
            &suite,
            &vars,
            run::now(),
            against,
            run::Unset::Skip,
        ),
        "record" => run::record_with(&socket, &suite, &vars, run::now(), run::Unset::Skip)?,
        _ => return Err(USAGE.to_owned()),
    };
    let report = run::report(&outcomes);
    for line in &report.lines {
        println!("{line}");
    }
    println!("{}", report.summary);
    Ok(if report.failed() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
