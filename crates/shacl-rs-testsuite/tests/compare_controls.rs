//! Negative controls for the report comparison: it must accept a report that
//! differs only in blank-node labels and reject every real difference.

use shacl_rs::rdf::{Graph, Term, named};
use shacl_rs::vocab::{rdf, sh};
use shacl_rs_testsuite::compare::{compare, messages, normalize};

const PREFIXES: &str = "@prefix sh: <http://www.w3.org/ns/shacl#> . @prefix ex: <http://ex/> .\n";

fn report(body: &str) -> (Graph, Term) {
    let graph = shacl_rs::io::parse_turtle(&format!("{PREFIXES}{body}"), None).unwrap();
    let node = graph
        .subjects(rdf::TYPE, &named(sh::VALIDATION_REPORT).into())
        .pop()
        .expect("a report node");
    (graph, node)
}

fn check(expected: &str, actual: &str) -> Result<(), String> {
    let (expected_graph, expected_node) = report(expected);
    let (actual_graph, actual_node) = report(actual);
    let keep = messages(&expected_graph, &expected_node);
    compare(
        &normalize(&expected_graph, &expected_node, &keep),
        &normalize(&actual_graph, &actual_node, &keep),
    )
}

const RESULT: &str = "[ a sh:ValidationResult ; sh:focusNode ex:a ; sh:value 1 ;
    sh:resultPath [ sh:inversePath ex:p ] ; sh:resultSeverity sh:Violation ;
    sh:sourceConstraintComponent sh:ClassConstraintComponent ; sh:sourceShape ex:S ]";

fn with_results(conforms: bool, results: &[&str]) -> String {
    let results: String = results
        .iter()
        .map(|r| format!("; sh:result {r} "))
        .collect();
    format!("[] a sh:ValidationReport ; sh:conforms {conforms} {results} .")
}

#[test]
fn accepts_equal_reports_and_ignores_unlisted_extras() {
    let expected = with_results(false, &[RESULT]);
    // Same report with a message and a detail the test does not state.
    let actual = with_results(
        false,
        &[&RESULT.replace(
            "sh:value 1 ;",
            "sh:value 1 ; sh:resultMessage \"generated\" ; sh:detail [ a sh:ValidationResult ] ;",
        )],
    );
    check(&expected, &actual).unwrap();
}

#[test]
fn rejects_real_differences() {
    let expected = with_results(false, &[RESULT]);
    let variants = [
        ("no results", with_results(false, &[])),
        ("conforms flipped", with_results(true, &[RESULT])),
        ("duplicate result", with_results(false, &[RESULT, RESULT])),
        (
            "other value",
            with_results(false, &[&RESULT.replace("sh:value 1", "sh:value 2")]),
        ),
        (
            "value missing",
            with_results(false, &[&RESULT.replace("sh:value 1 ;", "")]),
        ),
        (
            "other focus node",
            with_results(false, &[&RESULT.replace("ex:a", "ex:b")]),
        ),
        (
            "other severity",
            with_results(false, &[&RESULT.replace("sh:Violation", "sh:Warning")]),
        ),
        (
            "other component",
            with_results(false, &[&RESULT.replace("Class", "Datatype")]),
        ),
        (
            "other shape",
            with_results(false, &[&RESULT.replace("ex:S", "ex:T")]),
        ),
        (
            "other path",
            with_results(
                false,
                &[&RESULT.replace("sh:inversePath", "sh:zeroOrMorePath")],
            ),
        ),
        (
            "path missing",
            with_results(
                false,
                &[&RESULT.replace("sh:resultPath [ sh:inversePath ex:p ] ;", "")],
            ),
        ),
    ];
    for (name, actual) in variants {
        assert!(
            check(&expected, &actual).is_err(),
            "{name} should be rejected"
        );
    }
}

#[test]
fn messages_count_only_where_the_test_states_them() {
    let with_message = RESULT.replace("sh:value 1 ;", "sh:value 1 ; sh:resultMessage \"m\" ;");
    let expected = with_results(false, &[&with_message]);
    check(&expected, &with_results(false, &[&with_message])).unwrap();
    assert!(check(&expected, &with_results(false, &[RESULT])).is_err());
    let other = RESULT.replace("sh:value 1 ;", "sh:value 1 ; sh:resultMessage \"other\" ;");
    assert!(check(&expected, &with_results(false, &[&other])).is_err());
}

#[test]
fn blank_focus_nodes_must_be_the_same_node() {
    // Two distinct blank nodes are not interchangeable: they stand for
    // particular nodes of the data graph.
    let graph = shacl_rs::io::parse_turtle(
        &format!(
            "{PREFIXES} _:x ex:p 1 . _:y ex:p 2 .
             ex:A sh:conforms false ; sh:result [ sh:focusNode _:x ] .
             ex:B sh:conforms false ; sh:result [ sh:focusNode _:y ] ."
        ),
        None,
    )
    .unwrap();
    let keep = Default::default();
    let a = normalize(&graph, &named("http://ex/A").into(), &keep);
    let b = normalize(&graph, &named("http://ex/B").into(), &keep);
    assert!(compare(&a, &a).is_ok());
    assert!(
        compare(&a, &b).is_err(),
        "a different blank focus node must not match"
    );
}
