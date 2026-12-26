//! `gridcraft-cli python-check [--python PATH] [--code CODE]...`: which Python cells would use on
//! this machine, and what it can do, for a person or a reviewer checking a machine.
//!
//! It prints the interpreter found (uv's first), what runs and what the sandbox lets it read, and
//! the packages it can import, listed from inside the sandbox. Each `--code` runs through the same
//! worker and sandbox as a Python cell, in one shared set of variables, and prints its result. The
//! code comes from this command line, never from a workbook: the CLI doesn't run Python cells.
//! Exit status: 0 when Python started and all the code ran, 1 otherwise, 2 when GridCraft has no
//! sandbox for this kind of system.

use std::collections::BTreeMap;
use std::time::Duration;

use gridcraft_python::describe::{self, Interpreter};
use gridcraft_python::diagnostics;
use gridcraft_python::interp::{self, Detection, SearchEnv};
use gridcraft_python::process::ProcessTransport;
use gridcraft_python::{Client, Limits, Outcome, Output};
use gridcraft_sandbox::Support;

use crate::args::PythonCheckArgs;
use crate::error::CliError;
use crate::{Io, outln};

pub(crate) fn run(a: &PythonCheckArgs, io: &mut Io) -> Result<i32, CliError> {
    match inner(a, io) {
        Ok(code) => Ok(code),
        Err(CliError::Engine(message)) => Err(CliError::Engine(format!("python-check: {message}"))),
        Err(other) => Err(other),
    }
}

fn inner(a: &PythonCheckArgs, io: &mut Io) -> Result<i32, CliError> {
    match gridcraft_sandbox::support() {
        Support::Available(how) => outln!(io, "sandbox: available ({how})"),
        Support::Unsupported(why) => {
            outln!(io, "sandbox: unsupported ({why})");
            return Ok(2);
        }
    }
    let env = SearchEnv::from_process();
    outln!(io, "uv: {}", interp::find_uv(&env).map_or("not found".to_string(), |p| p.display().to_string()));
    let interpreter = match interp::detect(&env, a.python.as_deref(), interp::PROBE_TIMEOUT) {
        Detection::Found { path, .. } => describe::describe(&path, interp::PROBE_TIMEOUT)
            .map_err(|e| CliError::Engine(format!("couldn't ask {} what it is: {e:?}", path.display())))?,
        Detection::NoneFound => {
            outln!(io, "python: none found (Python {} or newer is needed)", interp::MIN_VERSION);
            setup_hint(io)?;
            return Ok(1);
        }
        Detection::TooOld { path, version } => {
            outln!(io, "python: {} is {version}; Python {} or newer is needed", path.display(), interp::MIN_VERSION);
            setup_hint(io)?;
            return Ok(1);
        }
        Detection::Stub { path } => {
            outln!(io, "python: {} is Apple's stub, which GridCraft doesn't use", path.display());
            setup_hint(io)?;
            return Ok(1);
        }
    };
    report(io, &interpreter)?;
    let mut client =
        Client::new(Box::new(ProcessTransport::confined(&interpreter, None)), Limits { timeout: Duration::from_secs(60), ..Limits::default() });
    let mut ok = list_packages(io, &mut client)?;
    for c in &a.code {
        ok &= run_code(io, &mut client, c)?;
    }
    Ok(if ok { 0 } else { 1 })
}

fn setup_hint(io: &mut Io) -> Result<(), CliError> {
    outln!(io, "to set up Python with uv:");
    for c in describe::uv_setup_commands(&describe::STARTER_PACKAGES) {
        outln!(io, "  {c}");
    }
    Ok(())
}

fn report(io: &mut Io, i: &Interpreter) -> Result<(), CliError> {
    outln!(io, "python: {} ({}, {})", i.path.display(), i.version, i.kind.label());
    outln!(io, "runs as: {}", i.run_as.display());
    for d in &i.site_dirs {
        outln!(io, "package folder: {}", d.display());
    }
    for d in &i.read_paths {
        outln!(io, "can read: {}", d.display());
    }
    Ok(())
}

fn list_packages(io: &mut Io, client: &mut Client) -> Result<bool, CliError> {
    match client.run(interp::LIST_PACKAGES, BTreeMap::new()) {
        Ok(Outcome::Ok { output: Output::Value(gridcraft_core::Value::Array(rows)), .. }) => {
            let names: Vec<String> = (0..rows.rows)
                .map(|r| {
                    let cell = |c| match rows.get(r, c) {
                        Some(gridcraft_core::Value::Text(t)) => t.to_string(),
                        _ => String::new(),
                    };
                    format!("{} {}", cell(0), cell(1))
                })
                .collect();
            outln!(io, "packages ({}): {}", names.len(), names.join(", "));
            Ok(true)
        }
        Ok(Outcome::Ok { .. }) => {
            outln!(io, "packages: none");
            Ok(true)
        }
        Ok(other) => {
            outln!(io, "python: didn't start: {}", describe_outcome(&other));
            Ok(false)
        }
        Err(e) => {
            outln!(io, "python: couldn't ask: {e:?}");
            Ok(false)
        }
    }
}

fn run_code(io: &mut Io, client: &mut Client, code: &str) -> Result<bool, CliError> {
    outln!(io, "code: {code}");
    match client.run(code, BTreeMap::new()) {
        Ok(Outcome::Ok { output, stdout }) => {
            if !stdout.is_empty() {
                outln!(io, "printed: {}", stdout.trim_end());
            }
            match output {
                Output::Value(v) => outln!(io, "result: {v:?}"),
                Output::Dated(d) => outln!(io, "result: {:?}, with {:?}", d.value, d.stamps),
                Output::Object { type_name, preview, .. } => outln!(io, "result: {type_name}: {preview}"),
            }
            Ok(true)
        }
        Ok(other) => {
            let kind = diagnostics::for_outcome(&other).map_or("", |d| d.kind.id);
            outln!(io, "failed ({kind}): {}", describe_outcome(&other));
            Ok(false)
        }
        Err(e) => {
            outln!(io, "failed: couldn't ask: {e:?}");
            Ok(false)
        }
    }
}

fn describe_outcome(o: &Outcome) -> String {
    match o {
        Outcome::Ok { .. } => "no error".into(),
        Outcome::PythonError { error, .. } => error.message.clone(),
        Outcome::TimedOut => "ran past its time limit".into(),
        Outcome::OverMemory { rss_bytes } => format!("went over its memory limit ({rss_bytes} bytes)"),
        Outcome::OutputTooLarge => "wrote a line over the cap".into(),
        Outcome::ProtocolViolation(m) | Outcome::Crashed(m) | Outcome::FailedToStart(m) => m.clone(),
    }
}
