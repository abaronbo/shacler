//! End-to-end checks of the `shacler` binary on files from the W3C suite.

use std::path::PathBuf;
use std::process::{Command, Output};

fn suite(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/data-shapes/shacl12-test-suite/tests/core")
        .join(file)
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_shacler"))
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
    let output = run(&[
        "validate",
        "--data",
        file.to_str().unwrap(),
        "--format",
        "text",
    ]);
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
    let output = run(&[
        "validate",
        "--data",
        file.to_str().unwrap(),
        "--format",
        "text",
    ]);
    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).starts_with("Conforms: true (0 results)"));
}

#[test]
fn the_report_is_turtle_by_default() {
    let file = suite("misc/deactivated-003.ttl");
    let output = run(&["validate", "--data", file.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0));
    let text = stdout(&output);
    assert!(text.contains("a sh:ValidationReport"), "{text}");
    assert!(text.contains("sh:conforms true"), "{text}");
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
    shacler::io::parse_turtle(&turtle, None).expect("the Turtle report parses");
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
    let output = run(&[
        "validate",
        "--data",
        file.to_str().unwrap(),
        "--format",
        "text",
    ]);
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
    let output = run(&[
        "validate",
        "--data",
        file.to_str().unwrap(),
        "--format",
        "text",
    ]);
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
    let inferred = shacler::io::parse_ntriples(&text).expect("the output parses");
    assert_eq!(inferred.len(), 12);

    // As Turtle, and together with the data.
    let output = run(&["infer", "--data", file]);
    assert_eq!(output.status.code(), Some(0));
    let turtle = shacler::io::parse_turtle(&stdout(&output), None).expect("the output parses");
    assert_eq!(turtle.len(), 12);
    let output = run(&[
        "infer",
        "--data",
        file,
        "--with-data",
        "--format",
        "ntriples",
    ]);
    let all = shacler::io::parse_ntriples(&stdout(&output)).expect("the output parses");
    let data = shacler::io::parse_turtle(&std::fs::read_to_string(file).unwrap(), None).unwrap();
    assert_eq!(all.len(), data.len() + 12);
}

#[test]
fn validation_uses_the_rules_a_shapes_graph_asks_for() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/family.ttl");
    let output = run(&[
        "validate",
        "--data",
        file.to_str().unwrap(),
        "--format",
        "text",
    ]);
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

#[test]
fn infer_evaluates_a_sparql_rl_rule_set() {
    let example = |file: &str| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(file)
    };
    let (data, rules) = (example("exposure.ttl"), example("exposure.srl"));
    let (data, rules) = (data.to_str().unwrap(), rules.to_str().unwrap());
    let output = run(&[
        "infer", "--data", data, "--rules", rules, "--format", "ntriples",
    ]);
    assert_eq!(output.status.code(), Some(0));
    let text = stdout(&output);
    assert_eq!(text.lines().count(), 19, "{text}");
    for expected in [
        // Recursion, negation, a count, and a blank node per solution.
        "<http://example.com/frontend> <http://example.com/exposedTo> <http://example.com/vuln1> .",
        "<http://example.com/logger> <http://example.com/status> <http://example.com/safeToDeploy> .",
        "<http://example.com/app> <http://example.com/vulnerabilityCount> \"2\"^^<http://www.w3.org/2001/XMLSchema#integer> .",
        "<http://example.com/concerns> <http://example.com/frontend> .",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }

    // As Turtle the output uses the prefixes of the rule set.
    let output = run(&["infer", "--data", data, "--rules", rules]);
    let text = stdout(&output);
    assert!(text.contains(":logger :status :safeToDeploy ."), "{text}");
    assert_eq!(shacler::io::parse_turtle(&text, None).unwrap().len(), 19);

    // A rule set is not combined with a shapes graph.
    let output = run(&["infer", "--data", data, "--rules", rules, "--shapes", data]);
    assert_eq!(output.status.code(), Some(2));

    // A document that is not a rule set says where, and exits with 2.
    let broken = std::env::temp_dir().join(format!("shacler-cli-{}.srl", std::process::id()));
    std::fs::write(
        &broken,
        "PREFIX : <http://example.com/>\nRULE { ?x :p ?y } WHERE { ?x :q 1 }\n",
    )
    .unwrap();
    let output = run(&["infer", "--data", data, "--rules", broken.to_str().unwrap()]);
    let _ = std::fs::remove_file(&broken);
    assert_eq!(output.status.code(), Some(2));
    assert!(stdout(&output).is_empty());
    let message = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        message.contains("not well-formed") && message.contains("line 2") && message.contains("?y"),
        "{message}"
    );

    let output = run(&[
        "infer",
        "--data",
        data,
        "--rules",
        rules,
        "--max-inferred-triples",
        "5",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("resource limit"));
}

#[test]
fn the_input_format_follows_the_extension_and_infer_writes_json_ld_and_rdf_xml() {
    use shacler::io::{Format, parse, parse_turtle, serialize};

    let family = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/family.ttl");
    let graph = parse_turtle(&std::fs::read_to_string(family).unwrap(), None).unwrap();
    let dir = std::env::temp_dir().join(format!("shacler-formats-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (extension, format) in [
        ("nt", Format::NTriples),
        ("trig", Format::TriG),
        ("jsonld", Format::JsonLd),
        ("json", Format::JsonLd),
        ("rdf", Format::RdfXml),
        ("owl", Format::RdfXml),
        ("xml", Format::RdfXml),
    ] {
        let file = dir.join(format!("family.{extension}"));
        std::fs::write(&file, serialize(&graph, format, &[]).unwrap()).unwrap();
        let output = run(&[
            "infer",
            "--data",
            file.to_str().unwrap(),
            "--format",
            "ntriples",
        ]);
        assert_eq!(output.status.code(), Some(0), ".{extension}");
        assert_eq!(stdout(&output).lines().count(), 12, ".{extension}");
    }
    std::fs::remove_dir_all(&dir).unwrap();

    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/family.ttl");
    for (name, format) in [("jsonld", Format::JsonLd), ("rdfxml", Format::RdfXml)] {
        let output = run(&["infer", "--data", file.to_str().unwrap(), "--format", name]);
        assert_eq!(output.status.code(), Some(0), "{name}");
        let inferred = parse(&stdout(&output), format, None).expect("the output parses");
        assert_eq!(inferred.len(), 12, "{name}");
    }
}

#[test]
fn turtle_saved_as_owl_xml_or_json_is_still_read_as_turtle() {
    let family = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/family.ttl");
    let text = std::fs::read_to_string(family).unwrap();
    let dir = std::env::temp_dir().join(format!("shacler-sniff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for extension in ["owl", "xml", "json"] {
        let file = dir.join(format!("family.{extension}"));
        std::fs::write(&file, &text).unwrap();
        let output = run(&[
            "infer",
            "--data",
            file.to_str().unwrap(),
            "--format",
            "ntriples",
        ]);
        assert_eq!(output.status.code(), Some(0), ".{extension}");
        assert_eq!(stdout(&output).lines().count(), 12, ".{extension}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
