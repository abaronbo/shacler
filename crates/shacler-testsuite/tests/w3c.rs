//! `cargo test -p shacler-testsuite` runs the W3C suite, one trial per test:
//! the tests of the main manifest, then the SPARQL-RL tests.
//!
//! Filter by folder with e.g. `cargo test -p shacler-testsuite -- core/node`
//! or `-- sparql-rl/eval`.
//! Tests listed in `ignored.toml` are reported as ignored. A test that is
//! listed there by name but passes is an error, so the list cannot go stale.

use libtest_mimic::{Arguments, Failed, Trial};
use shacler_testsuite::{Outcome, run_srl_suite, run_suite, table};

fn main() {
    let args = Arguments::from_args();
    let (runs, srl_runs) = match run_suite().and_then(|runs| Ok((runs, run_srl_suite()?))) {
        Ok(runs) => runs,
        Err(e) => {
            eprintln!("could not load the test suite: {e}");
            eprintln!(
                "is the suite cloned? run: git clone --depth 1 -b gh-pages https://github.com/w3c/data-shapes vendor/data-shapes"
            );
            std::process::exit(2);
        }
    };
    let summary = format!("{}\nSPARQL-RL\n{}", table(&runs), table(&srl_runs));

    let trials: Vec<Trial> = runs
        .into_iter()
        .chain(srl_runs)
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
