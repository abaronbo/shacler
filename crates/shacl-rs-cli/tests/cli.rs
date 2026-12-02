//! End-to-end checks of the `shacl-rs` binary on files from the W3C suite.

use std::path::PathBuf;
use std::process::{Command, Output};

fn suite(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/data-shapes/shacl12-test-suite/tests/core")
        .join(file)
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_shacl-rs"))
        .args(args)
        .output()
        .expect("the binary runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn non_conforming_data_exits_with_1_and_lists_the_results() {
    let file = suite("property/someValue-001.ttl");
    let output = run(&["validate", "--data", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let text = stdout(&output);
    assert!(text.starts_with("Conforms: false (1 result)"), "{text}");
    assert!(
        text.contains("Violation at <http://example.com/ns#Alice>"),
        "{text}"
    );
    assert!(text.contains("sh:SomeValueConstraintComponent"), "{text}");
}

#[test]
fn conforming_data_exits_with_0() {
    let file = suite("misc/deactivated-003.ttl");
    let output = run(&["validate", "--data", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).starts_with("Conforms: true (0 results)"));
}

#[test]
fn allowed_severities_are_reported_but_do_not_break_conformance() {
    let file = suite("validation-reports/conformance-disallows-001.ttl");
    let file = file.to_str().unwrap();
    assert_eq!(run(&["validate", "--data", file]).status.code(), Some(1));
    let output = run(&[
        "validate",
        "--data",
        file,
        "--allow-severity",
        "warning",
        "info",
        "--format",
        "turtle",
    ]);
    assert_eq!(output.status.code(), Some(0));
    let turtle = stdout(&output);
    assert!(turtle.contains("sh:conforms true"), "{turtle}");
    assert!(
        turtle.contains("sh:conformanceDisallows sh:Violation"),
        "{turtle}"
    );
    assert!(turtle.contains("sh:resultSeverity sh:Warning"), "{turtle}");
    shacl_rs::io::parse_turtle(&turtle, None).expect("the Turtle report parses");
}

#[test]
fn separate_shapes_file() {
    let data = suite("targets/shape-001-data.ttl");
    let shapes = suite("targets/shape-001.ttl");
    let output = run(&[
        "validate",
        "--data",
        data.to_str().unwrap(),
        "--shapes",
        shapes.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("sh:MaxCountConstraintComponent"));
}

#[test]
fn sparql_constraints_and_components_are_validated() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/orders.ttl");
    let output = run(&["validate", "--data", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let text = stdout(&output);
    assert!(text.starts_with("Conforms: false (2 results)"), "{text}");
    assert!(
        text.contains("The total is 50, but the lines add up to 35."),
        "{text}"
    );
    assert!(
        text.contains("constraint: <http://example.com/TotalMatchesLines>"),
        "{text}"
    );
    assert!(
        text.contains("component:  <http://example.com/CurrencyComponent>"),
        "{text}"
    );
}

#[test]
fn node_expressions_are_evaluated() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/library.ttl");
    let output = run(&["validate", "--data", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let text = stdout(&output);
    assert!(text.starts_with("Conforms: false (3 results)"), "{text}");
    for expected in [
        // A derived value, an expression constraint with a custom function,
        // and a shape that the data chooses.
        "A member may have at most 2 books on loan.",
        "Violation at <http://example.com/ben>, path <http://example.com/borrowed>",
        "constraint: <http://example.com/ReferenceShape>",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
}

#[test]
fn problems_exit_with_2() {
    let output = run(&["validate", "--data", "/no/such/file.ttl"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("error:"));
    assert_eq!(run(&["validate"]).status.code(), Some(2));
}

#[test]
fn infer_prints_the_inferred_triples() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/family.ttl");
    let file = file.to_str().unwrap();
    let output = run(&["infer", "--data", file, "--format", "ntriples"]);
    assert_eq!(output.status.code(), Some(0));
    let text = stdout(&output);
    assert_eq!(text.lines().count(), 12, "{text}");
    for expected in [
        // A triple rule, a SPARQL rule with a condition, a rule template.
        "<http://example.com/ann> <http://example.com/childCount> \"2\"^^<http://www.w3.org/2001/XMLSchema#integer> .",
        "<http://example.com/ann> <http://example.com/grandchild> <http://example.com/dan> .",
        "<http://example.com/dan> <http://example.com/parent> <http://example.com/fay> .",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    let inferred = shacl_rs::io::parse_ntriples(&text).expect("the output parses");
    assert_eq!(inferred.len(), 12);

    // As Turtle, and together with the data.
    let output = run(&["infer", "--data", file]);
    assert_eq!(output.status.code(), Some(0));
    let turtle = shacl_rs::io::parse_turtle(&stdout(&output), None).expect("the output parses");
    assert_eq!(turtle.len(), 12);
    let output = run(&[
        "infer",
        "--data",
        file,
        "--with-data",
        "--format",
        "ntriples",
    ]);
    let all = shacl_rs::io::parse_ntriples(&stdout(&output)).expect("the output parses");
    let data = shacl_rs::io::parse_turtle(&std::fs::read_to_string(file).unwrap(), None).unwrap();
    assert_eq!(all.len(), data.len() + 12);
}

#[test]
fn validation_uses_the_rules_a_shapes_graph_asks_for() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/family.ttl");
    let output = run(&["validate", "--data", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let text = stdout(&output);
    assert!(text.starts_with("Conforms: false (1 result)"), "{text}");
    assert!(text.contains("A person has at most two parents."), "{text}");
}

#[test]
fn infer_takes_rule_sets_and_reports_failures() {
    let rules = |file: &str| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/data-shapes/shacl12-test-suite/tests/inference-rules")
            .join(file)
    };
    let file = rules("rules-entailment-ruleset-validation.ttl");
    let file = file.to_str().unwrap();
    let all = stdout(&run(&["infer", "--data", file, "--format", "ntriples"]));
    assert!(
        all.contains("#fullName>") && all.contains("#nickname>"),
        "{all}"
    );
    let set = stdout(&run(&[
        "infer",
        "--data",
        file,
        "--format",
        "ntriples",
        "--rule-set",
        "http://example.com/ns#FullNameRules",
    ]));
    assert!(
        set.contains("#fullName>") && !set.contains("#nickname>"),
        "{set}"
    );

    let unknown = rules("unknown-rule-type.ttl");
    let output = run(&["infer", "--data", unknown.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stdout(&output).is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("error: rule failure"));

    let limited = rules("run-once-blank-node-feed.ttl");
    let output = run(&[
        "infer",
        "--data",
        limited.to_str().unwrap(),
        "--max-rule-iterations",
        "2",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("resource limit"));
}
