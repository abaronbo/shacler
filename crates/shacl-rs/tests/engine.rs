//! Behaviour the W3C suite does not pin down: recursion, failures, options
//! and the public API.

use shacl_rs::rdf::named;
use shacl_rs::vocab::sh;
use shacl_rs::{
    FailureKind, Graph, Options, Shapes, Term, ValidationReport, io, validate, validate_node,
};

const PREFIXES: &str = "@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix ex: <http://ex/> .\n";

fn graph(body: &str) -> Graph {
    io::parse_turtle(&format!("{PREFIXES}{body}"), None).expect("valid Turtle")
}

fn ex(local: &str) -> Term {
    named(&format!("http://ex/{local}")).into()
}

fn run(shapes: &str, data: &str) -> Result<ValidationReport, shacl_rs::Failure> {
    validate(
        &graph(data),
        &Shapes::compile(&graph(shapes)),
        &Options::default(),
    )
}

fn focus_nodes(report: &ValidationReport) -> Vec<String> {
    let mut nodes: Vec<String> = report
        .results
        .iter()
        .map(|r| {
            r.focus_node
                .to_string()
                .replace("<http://ex/", "")
                .replace('>', "")
        })
        .collect();
    nodes.sort();
    nodes
}

const PERSON: &str = "ex:Person a sh:NodeShape ; sh:targetClass ex:P ;
    sh:property [ sh:path ex:name ; sh:minCount 1 ] ;
    sh:property [ sh:path ex:knows ; sh:node ex:Person ] .";

#[test]
fn recursive_shapes_accept_cyclic_data_that_has_no_other_fault() {
    let report = run(
        PERSON,
        "ex:a a ex:P ; ex:name 'A' ; ex:knows ex:b . ex:b a ex:P ; ex:name 'B' ; ex:knows ex:a .",
    )
    .unwrap();
    assert!(report.conforms);
    assert!(report.results.is_empty());
}

#[test]
fn recursive_shapes_still_find_faults_inside_a_cycle() {
    // b has no name, so b fails, and a fails because it knows b.
    let report = run(
        PERSON,
        "ex:a a ex:P ; ex:name 'A' ; ex:knows ex:b . ex:b a ex:P ; ex:knows ex:a .",
    )
    .unwrap();
    assert!(!report.conforms);
    assert_eq!(focus_nodes(&report), ["a", "b", "b"]);
}

#[test]
fn recursion_through_negation_is_a_failure_not_a_guess() {
    let shapes = "ex:S a sh:NodeShape ; sh:targetNode ex:a ;
        sh:property [ sh:path ex:next ; sh:not ex:S ] .";
    let failure = run(shapes, "ex:a ex:next ex:a .").unwrap_err();
    assert_eq!(failure.kind(), FailureKind::UnsupportedRecursion);
    // The same shapes are fine on data that does not loop.
    let report = run(shapes, "ex:a ex:next ex:b .").unwrap();
    assert_eq!(focus_nodes(&report), ["a"]);
}

#[test]
fn deep_nesting_fails_instead_of_overflowing_the_stack() {
    let shapes = "ex:S a sh:NodeShape ; sh:targetNode ex:n0 ;
        sh:property [ sh:path ex:next ; sh:node ex:S ] .";
    let data: String = (0..2000)
        .map(|i| format!("ex:n{i} ex:next ex:n{} .\n", i + 1))
        .collect();
    let failure = run(shapes, &data).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::ResourceLimit);
    // A higher limit lets the same input through.
    let options = Options {
        max_depth: 5000,
        ..Options::default()
    };
    let report = std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || validate(&graph(&data), &Shapes::compile(&graph(shapes)), &options))
        .unwrap()
        .join()
        .unwrap()
        .unwrap();
    assert!(report.conforms);
}

#[test]
fn an_ill_formed_shape_is_a_failure_only_when_it_is_used() {
    let broken = "ex:Broken a sh:NodeShape ; sh:minLength 'three' .";
    let shapes = Shapes::compile(&graph(&format!(
        "{broken} ex:Ok a sh:NodeShape ; sh:targetNode ex:a ; sh:nodeKind sh:IRI ."
    )));
    assert_eq!(shapes.diagnostics().len(), 1);
    assert!(!shapes.diagnostics()[0].unsupported);
    assert!(
        validate(&graph("ex:a ex:p 1 ."), &shapes, &Options::default())
            .unwrap()
            .conforms
    );

    let failure = run(
        &format!("{broken} ex:Broken sh:targetNode ex:a ."),
        "ex:a ex:p 1 .",
    )
    .unwrap_err();
    assert_eq!(failure.kind(), FailureKind::IllFormedShapesGraph);
    assert_eq!(failure.shape(), Some(&ex("Broken")));

    // Reached through another shape.
    let failure = run(
        &format!("{broken} ex:Outer a sh:NodeShape ; sh:targetNode ex:a ; sh:node ex:Broken ."),
        "ex:a ex:p 1 .",
    )
    .unwrap_err();
    assert_eq!(failure.kind(), FailureKind::IllFormedShapesGraph);
}

#[test]
fn a_broken_target_declaration_is_not_skipped_silently() {
    let failure = run(
        "ex:S a sh:NodeShape ; sh:targetClass 'Person' ; sh:nodeKind sh:IRI .",
        "ex:a ex:p 1 .",
    )
    .unwrap_err();
    assert_eq!(failure.kind(), FailureKind::IllFormedShapesGraph);
}

#[test]
fn features_outside_core_are_reported_as_unsupported() {
    let shapes = "ex:S a sh:NodeShape ; sh:targetNode ex:a ;
        sh:sparql [ sh:select 'SELECT $this WHERE { $this ?p ?o }' ] .";
    let failure = run(shapes, "ex:a ex:p 1 .").unwrap_err();
    assert_eq!(failure.kind(), FailureKind::Unsupported);
}

#[test]
fn validate_node_ignores_targets() {
    let shapes = Shapes::compile(&graph(
        "ex:S a sh:NodeShape ; sh:targetNode ex:other ; sh:class ex:C .",
    ));
    let data = graph("ex:a a ex:C . ex:b a ex:D .");
    let options = Options::default();
    assert!(
        validate_node(&data, &shapes, &options, &ex("a"), &ex("S"))
            .unwrap()
            .conforms
    );
    assert!(
        !validate_node(&data, &shapes, &options, &ex("b"), &ex("S"))
            .unwrap()
            .conforms
    );
    assert!(validate_node(&data, &shapes, &options, &ex("a"), &ex("NoSuchShape")).is_err());
}

#[test]
fn subclass_triples_can_come_from_the_shapes_graph() {
    let shapes = Shapes::compile(&graph(
        "ex:Student rdfs:subClassOf ex:Person .
         ex:S a sh:NodeShape ; sh:targetClass ex:Person ; sh:property [ sh:path ex:name ; sh:minCount 1 ] .",
    ));
    let data = graph("ex:a a ex:Student .");
    assert!(
        validate(&data, &shapes, &Options::default())
            .unwrap()
            .conforms
    );
    let options = Options {
        subclass_of_in_shapes_graph: true,
        ..Options::default()
    };
    assert!(!validate(&data, &shapes, &options).unwrap().conforms);
}

#[test]
fn the_conformance_set_applies_to_nested_checks_too() {
    // The inner shape only produces a warning.
    let shapes = Shapes::compile(&graph(
        "ex:Inner a sh:NodeShape ; sh:severity sh:Warning ; sh:class ex:C .
         ex:Outer a sh:NodeShape ; sh:targetNode ex:a ; sh:node ex:Inner .",
    ));
    let data = graph("ex:a ex:p 1 .");
    // Default set: a warning breaks conformance, so sh:node reports a violation.
    let report = validate(&data, &shapes, &Options::default()).unwrap();
    assert_eq!(report.results.len(), 1);
    assert!(!report.conforms);
    assert!(report.conformance_disallows.is_none());
    // Only violations disallowed: the warning no longer breaks sh:node.
    let options = Options {
        conformance_disallows: Some(vec![named(sh::VIOLATION)]),
        ..Options::default()
    };
    let report = validate(&data, &shapes, &options).unwrap();
    assert!(report.results.is_empty());
    assert!(report.conforms);
    assert_eq!(
        report.conformance_disallows,
        Some(vec![named(sh::VIOLATION)])
    );
}

#[test]
fn the_report_round_trips_through_turtle() {
    let report = run(
        "ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:message 'needs a name'@en ;
            sh:property [ sh:path ( ex:p [ sh:inversePath ex:q ] ) ; sh:minCount 1 ] .",
        "ex:a ex:x 1 .",
    )
    .unwrap();
    assert_eq!(report.results.len(), 1);
    let turtle = report.to_turtle();
    let parsed = io::parse_turtle(&turtle, None).expect("the report is valid Turtle");
    assert_eq!(parsed.len(), report.to_graph().len());
    assert_eq!(report.to_turtle(), turtle, "serialisation is deterministic");
}

#[test]
fn public_types_can_cross_threads() {
    fn assert_send_sync<T: Send + Sync + 'static>() {}
    assert_send_sync::<Graph>();
    assert_send_sync::<Shapes>();
    assert_send_sync::<Options>();
    assert_send_sync::<ValidationReport>();
    assert_send_sync::<shacl_rs::Failure>();
}
