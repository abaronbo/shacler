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
fn features_that_are_not_implemented_are_reported_as_unsupported() {
    for feature in [
        "sh:target [ a ex:SomeTarget ]",
        "sh:entailment <http://www.w3.org/ns/entailment/RDFS>",
    ] {
        let shapes = format!("ex:S a sh:NodeShape ; sh:targetNode ex:a ; {feature} .");
        let failure = run(&shapes, "ex:a ex:p 1 .").unwrap_err();
        assert_eq!(failure.kind(), FailureKind::Unsupported, "{feature}");
    }
}

/// Built without the `sparql` feature, triple rules are executed and a
/// SPARQL rule is reported as what it is: something this build cannot run.
#[cfg(not(feature = "sparql"))]
#[test]
fn without_the_sparql_feature_only_triple_rules_run() {
    let data = graph("ex:a a ex:Thing .");
    let infer = |rule: &str| {
        let shapes = format!("ex:S a sh:NodeShape ; sh:targetClass ex:Thing ; sh:rule {rule} .");
        shacl_rs::infer(
            &data,
            &Shapes::compile(&graph(&shapes)),
            &Options::default(),
            &[],
        )
    };
    let inferred = infer("[ a sh:TripleRule ; sh:predicate ex:seen ; sh:object true ]").unwrap();
    assert_eq!(inferred.len(), 1);
    let failure = infer("[ a sh:SPARQLRule ; sh:construct 'CONSTRUCT { $this ex:p 1 } WHERE {}' ]")
        .unwrap_err();
    assert_eq!(failure.kind(), FailureKind::Unsupported, "{failure}");
    // A rule with both types falls back on the one that works.
    let both = infer(
        "[ a sh:SPARQLRule , sh:TripleRule ; sh:predicate ex:seen ; sh:object true ;
           sh:construct 'CONSTRUCT { $this ex:p 1 } WHERE {}' ]",
    )
    .unwrap();
    assert_eq!(both.len(), 1);
}

/// Built without the `sparql` feature, a SPARQL-RL rule set is still
/// parsed and checked, and its data blocks are still inferred; evaluating a
/// rule is something this build cannot do.
#[cfg(not(feature = "sparql"))]
#[test]
fn without_the_sparql_feature_sparql_rl_rules_are_not_evaluated() {
    use shacl_rs::srl::{ErrorKind, RuleSet, infer};
    let prefix = "PREFIX ex: <http://ex/> ";
    let parse = |document: &str| RuleSet::parse(&format!("{prefix}{document}"), None);
    assert_eq!(
        parse("RULE { ?s ex:p } WHERE { }").unwrap_err().kind(),
        ErrorKind::Syntax
    );
    assert_eq!(
        parse("RULE { ?s ex:p ?o } WHERE { ?s ex:q 1 }")
            .unwrap_err()
            .kind(),
        ErrorKind::NotWellFormed
    );
    assert_eq!(
        parse("RULE { ?s ex:p 1 } WHERE { ?s ex:q 1 NOT { ?s ex:p 1 } }")
            .unwrap_err()
            .kind(),
        ErrorKind::NotStratified
    );

    let data = graph("ex:a ex:q 1 .");
    let only_data = parse("DATA { ex:b ex:q 2 }").unwrap();
    let inferred = infer(&data, &only_data, &Options::default()).unwrap();
    assert_eq!(inferred.len(), 1);
    let rules = parse("DATA { ex:b ex:q 2 } RULE { ?s ex:p 1 } WHERE { ?s ex:q 1 }").unwrap();
    let failure = infer(&data, &rules, &Options::default()).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::Unsupported, "{failure}");
}

#[test]
fn a_blank_node_that_is_no_node_expression_is_ill_formed() {
    for feature in [
        "sh:expression [ sh:path ex:p ]",
        "sh:targetNode [ sh:path ex:p ]",
        "sh:deactivated [ ex:unknown 1 ]",
    ] {
        let shapes = format!("ex:S a sh:NodeShape ; sh:targetNode ex:a ; {feature} .");
        let failure = run(&shapes, "ex:a ex:p 1 .").unwrap_err();
        assert_eq!(
            failure.kind(),
            FailureKind::IllFormedShapesGraph,
            "{feature}"
        );
        assert!(failure.message().contains("not a node expression"));
    }
}

/// Built without the `sparql` feature, the engine says so instead of
/// ignoring what it cannot check.
#[cfg(not(feature = "sparql"))]
#[test]
fn without_the_sparql_feature_sparql_is_reported_as_unsupported() {
    for feature in [
        "sh:sparql [ sh:select 'SELECT $this WHERE { $this ?p ?o }' ]",
        "sh:targetNode [ sh:select 'SELECT ?s WHERE { ?s ?p ?o }' ]",
        "ex:flag true",
    ] {
        let shapes = format!(
            "ex:C a sh:ConstraintComponent ; sh:parameter [ sh:path ex:flag ] ;
                sh:validator [ sh:ask 'ASK {{ }}' ] .
            ex:S a sh:NodeShape ; sh:targetNode ex:a ; {feature} ."
        );
        let failure = run(&shapes, "ex:a ex:p 1 .").unwrap_err();
        assert_eq!(failure.kind(), FailureKind::Unsupported, "{feature}");
    }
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

const NESTED: &str = "ex:Person a sh:NodeShape ; sh:targetClass ex:P ;
    sh:property [ sh:path ex:address ; sh:node ex:Address ] .
 ex:Address a sh:NodeShape ;
    sh:property [ sh:path ex:city ; sh:minCount 1 ; sh:message 'An address needs a city.' ] ;
    sh:property [ sh:path ex:zip ; sh:pattern '^[0-9]+$' ] .";

#[test]
fn details_explain_why_a_nested_shape_failed() {
    let report = run(
        NESTED,
        "ex:a a ex:P ; ex:address ex:home . ex:home ex:zip 'abc' .",
    )
    .unwrap();
    assert_eq!(report.results.len(), 1);
    let result = &report.results[0];
    assert_eq!(result.focus_node, ex("a"));
    assert!(result.generated_message);
    assert_eq!(
        result.messages[0].value(),
        "Value must conform to shape <http://ex/Address>"
    );
    // Both faults of the address, each with the address as focus node.
    assert_eq!(result.details.len(), 2);
    assert!(result.details.iter().all(|d| d.focus_node == ex("home")));
    let messages: Vec<&str> = result
        .details
        .iter()
        .map(|d| d.messages[0].value())
        .collect();
    assert!(messages.contains(&"An address needs a city."));
    assert!(messages.contains(&"Value must match the pattern \"^[0-9]+$\""));
    let declared = result
        .details
        .iter()
        .find(|d| !d.generated_message)
        .unwrap();
    assert_eq!(declared.messages[0].value(), "An address needs a city.");

    // The details are in the RDF report as sh:detail.
    let graph = report.to_graph();
    assert_eq!(graph.with_predicate(sh::DETAIL).len(), 2);
    assert_eq!(graph.with_predicate(sh::RESULT).len(), 1);
}

#[test]
fn details_and_generated_messages_can_be_turned_off() {
    let shapes = Shapes::compile(&graph(NESTED));
    let data = graph("ex:a a ex:P ; ex:address ex:home . ex:home ex:zip 'abc' .");
    let options = Options {
        detail_depth: 0,
        default_messages: false,
        ..Options::default()
    };
    let report = validate(&data, &shapes, &options).unwrap();
    assert_eq!(report.results.len(), 1);
    assert!(report.results[0].details.is_empty());
    assert!(report.results[0].messages.is_empty());
    assert!(!report.results[0].generated_message);
}

#[test]
fn details_stop_at_cycles_and_at_the_depth_limit() {
    // b lacks a name; a and b know each other, so explaining a leads to b and
    // back to a.
    let data = "ex:a a ex:P ; ex:name 'A' ; ex:knows ex:b . ex:b a ex:P ; ex:knows ex:a .";
    let report = run(PERSON, data).unwrap();
    fn depth(results: &[shacl_rs::ValidationResult]) -> usize {
        results
            .iter()
            .map(|r| 1 + depth(&r.details))
            .max()
            .unwrap_or(0)
    }
    let levels = depth(&report.results);
    assert!((2..=4).contains(&levels), "details nest {levels} levels");

    let options = Options {
        detail_depth: 1,
        ..Options::default()
    };
    let report = validate(&graph(data), &Shapes::compile(&graph(PERSON)), &options).unwrap();
    assert_eq!(depth(&report.results), 2);
}

#[test]
fn logical_components_explain_the_members_that_failed() {
    let shapes = "ex:S a sh:NodeShape ; sh:targetNode ex:a ;
        sh:or ( [ sh:datatype <http://www.w3.org/2001/XMLSchema#string> ] [ sh:class ex:C ] ) .";
    let report = run(shapes, "ex:a ex:p 1 .").unwrap();
    assert_eq!(report.results.len(), 1);
    assert_eq!(
        report.results[0].messages[0].value(),
        "Value must conform to at least one of the 2 listed shapes"
    );
    assert_eq!(report.results[0].details.len(), 2);
}

#[test]
fn json_report_has_the_documented_structure() {
    let report = run(
        NESTED,
        "ex:a a ex:P ; ex:address ex:home . ex:home ex:zip 'a\"b' .",
    )
    .unwrap();
    let json = report.to_json();
    assert!(json.starts_with("{\"conforms\":false,\"conformanceDisallows\":null,\"results\":[{"));
    assert!(json.contains("\"focusNode\":{\"type\":\"iri\",\"value\":\"http://ex/a\"}"));
    assert!(json.contains("\"resultPath\":\"<http://ex/address>\""));
    assert!(
        json.contains("\"value\":\"a\\\"b\""),
        "quotes are escaped: {json}"
    );
    assert!(json.contains("\"generatedMessage\":true"));
    assert!(json.contains("\"details\":[{"));
}
