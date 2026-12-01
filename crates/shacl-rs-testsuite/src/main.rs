//! Runs the suite and writes reports.
//!
//! ```text
//! cargo run -p shacl-rs-testsuite -- [--conformance <file.md>] [--earl <file.ttl>] [--failures]
//! ```

use std::path::PathBuf;
use std::process::{Command, ExitCode};

use shacl_rs_testsuite::{Outcome, conformance_markdown, earl, run_suite, suite_root, table};

fn main() -> ExitCode {
    let mut conformance: Option<PathBuf> = None;
    let mut earl_path: Option<PathBuf> = None;
    let mut show_failures = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--conformance" => conformance = args.next().map(PathBuf::from),
            "--earl" => earl_path = args.next().map(PathBuf::from),
            "--failures" => show_failures = true,
            other => {
                eprintln!("unknown argument: {other}");
                eprintln!("usage: [--conformance <file.md>] [--earl <file.ttl>] [--failures]");
                return ExitCode::from(2);
            }
        }
    }

    let runs = match run_suite() {
        Ok(runs) => runs,
        Err(e) => {
            eprintln!("could not load the test suite: {e}");
            return ExitCode::from(2);
        }
    };
    if show_failures {
        for run in &runs {
            if let Outcome::Fail(message) = &run.outcome {
                println!("FAIL {}\n{message}", run.test.id);
            }
        }
    }
    print!("{}", table(&runs));

    if let Some(path) = conformance {
        let commit = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(suite_root())
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".to_owned());
        if let Err(e) = std::fs::write(&path, conformance_markdown(&runs, &commit)) {
            eprintln!("{}: {e}", path.display());
            return ExitCode::from(2);
        }
    }
    if let Some(path) = earl_path {
        if let Err(e) = std::fs::write(&path, earl(&runs)) {
            eprintln!("{}: {e}", path.display());
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
