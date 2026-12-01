//! `cargo test -p shacl-rs-testsuite` runs the W3C suite, one trial per test.
//!
//! Filter by folder with e.g. `cargo test -p shacl-rs-testsuite -- core/node`.
//! Tests listed in `ignored.toml` are reported as ignored. A test that is
//! listed there by name but passes is an error, so the list cannot go stale.

use libtest_mimic::{Arguments, Failed, Trial};
use shacl_rs_testsuite::{Outcome, run_suite, table};

fn main() {
    let args = Arguments::from_args();
    let runs = match run_suite() {
        Ok(runs) => runs,
        Err(e) => {
            eprintln!("could not load the test suite: {e}");
            eprintln!("is the submodule checked out? run: git submodule update --init");
            std::process::exit(2);
        }
    };
    let summary = table(&runs);

    let trials: Vec<Trial> = runs
        .into_iter()
        .map(|run| {
            let outcome = run.outcome;
            let stale = matches!(&run.ignored, Some(i) if i.exact) && outcome == Outcome::Pass;
            let ignored = run.ignored.is_some() && !stale;
            Trial::test(run.test.id, move || match outcome {
                Outcome::Pass if stale => Err(Failed::from(
                    "this test passes now: remove it from ignored.toml",
                )),
                Outcome::Pass => Ok(()),
                Outcome::Fail(message) | Outcome::Unsupported(message) => {
                    Err(Failed::from(message))
                }
            })
            .with_ignored_flag(ignored)
        })
        .collect();

    let conclusion = libtest_mimic::run(&args, trials);
    println!("\n{summary}");
    conclusion.exit();
}
