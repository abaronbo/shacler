//! Runs the suite and writes reports.
//!
//! ```text
//! cargo run -p shacler-testsuite -- [--conformance <file.md>] [--earl <file.ttl>]
//!                                    [--srl-earl <file.ttl>] [--cases <file.json>]
//!                                    [--failures]
//! ```
//!
//! `--earl` writes the report of the tests of the main manifest, `--srl-earl`
//! the one of the SPARQL-RL tests, which has its own place on the W3C page.

use std::path::PathBuf;
use std::process::{Command, ExitCode};

use shacler_testsuite::{
    Outcome, conformance_markdown, earl, run_srl_suite, run_suite, suite_root, table, utc_now,
    validate_cases,
};

fn main() -> ExitCode {
    let mut conformance: Option<PathBuf> = None;
    let mut earl_path: Option<PathBuf> = None;
    let mut srl_earl_path: Option<PathBuf> = None;
    let mut cases_path: Option<PathBuf> = None;
    let mut show_failures = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--conformance" => conformance = args.next().map(PathBuf::from),
            "--earl" => earl_path = args.next().map(PathBuf::from),
            "--srl-earl" => srl_earl_path = args.next().map(PathBuf::from),
            "--cases" => cases_path = args.next().map(PathBuf::from),
            "--failures" => show_failures = true,
            other => {
                eprintln!("unknown argument: {other}");
                eprintln!(
                    "usage: [--conformance <file.md>] [--earl <file.ttl>] [--srl-earl <file.ttl>] [--cases <file.json>] [--failures]"
                );
                return ExitCode::from(2);
            }
        }
    }

    let (runs, srl_runs) = match run_suite().and_then(|runs| Ok((runs, run_srl_suite()?))) {
        Ok(runs) => runs,
        Err(e) => {
            eprintln!("could not load the test suite: {e}");
            return ExitCode::from(2);
        }
    };
    if show_failures {
        for run in runs.iter().chain(&srl_runs) {
            match &run.outcome {
                Outcome::Fail(message) => println!("FAIL {}\n{message}", run.test.id),
                Outcome::Unsupported(message) => {
                    println!("UNSUPPORTED {}\n{message}", run.test.id);
                }
                Outcome::Pass => {}
            }
        }
    }
    print!("{}", table(&runs));
    print!("\nSPARQL-RL\n{}", table(&srl_runs));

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
        if let Err(e) = std::fs::write(&path, conformance_markdown(&runs, &srl_runs, &commit)) {
            eprintln!("{}: {e}", path.display());
            return ExitCode::from(2);
        }
    }
    let date = utc_now();
    for (path, runs) in [(earl_path, &runs), (srl_earl_path, &srl_runs)] {
        let Some(path) = path else {
            continue;
        };
        if let Err(e) = std::fs::write(&path, earl(runs, &date)) {
            eprintln!("{}: {e}", path.display());
            return ExitCode::from(2);
        }
    }
    if let Some(path) = cases_path {
        let written = validate_cases().and_then(|json| {
            std::fs::write(&path, json).map_err(|e| format!("{}: {e}", path.display()))
        });
        if let Err(e) = written {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
