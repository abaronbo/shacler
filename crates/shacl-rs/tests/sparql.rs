//! SHACL-SPARQL behaviour beyond what the W3C suite pins down: result
//! mapping details, messages, constraint components, the query-based node
//! expressions and the ways a query can be refused.
#![cfg(feature = "sparql")]

use shacl_rs::rdf::named;
use shacl_rs::vocab::sh;
use shacl_rs::{FailureKind, Graph, Options, Shapes, Term, ValidationReport, io, validate};

const PREFIXES: &str = "@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix owl: <http://www.w3.org/2002/07/owl#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
@prefix ex: <http://ex/> .
ex: a owl:Ontology ; sh:declare [ sh:prefix 'ex' ; sh:namespace 'http://ex/'^^xsd:anyURI ] .\n";

const PEOPLE: &str = "ex:ann a ex:Person ; ex:age 30 ; ex:knows ex:bob .
    ex:bob a ex:Person ; ex:age 12 .
    ex:kid a ex:Person ; ex:age 7 ; ex:knows _:anon .
    _:anon a ex:Person ; ex:age 3 .";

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

/// The focus nodes of a report, as local names; blank nodes as `_`.
fn focus_nodes(report: &ValidationReport) -> Vec<String> {
    let mut nodes: Vec<String> = report
        .results
        .iter()
        .map(|r| match &r.focus_node {
            Term::NamedNode(n) => n.as_str().replace("http://ex/", ""),
            _ => "_".to_owned(),
        })
        .collect();
    nodes.sort();
    nodes
}

fn messages(report: &ValidationReport) -> Vec<String> {
    let mut messages: Vec<String> = report
        .results
        .iter()
        .flat_map(|r| r.messages.iter().map(|m| m.value().to_owned()))
        .collect();
    messages.sort();
    messages
}

#[test]
fn a_solution_becomes_a_result() {
    let shapes = "ex:Adult a sh:NodeShape ; sh:targetClass ex:Person ; sh:sparql ex:AdultRule .
        ex:AdultRule sh:severity sh:Warning ;
            sh:message 'Age {?age} of {$this} is under {?limit}'@en ;
            sh:select '''SELECT $this (ex:age AS ?path) (?age AS ?value) ?age ?limit
                WHERE { $this ex:age ?age . BIND (18 AS ?limit) FILTER (?age < ?limit) }''' .";
    let report = run(shapes, PEOPLE).unwrap();
    assert!(!report.conforms);
    assert_eq!(focus_nodes(&report), ["_", "bob", "kid"]);
    let bob = report
        .results
        .iter()
        .find(|r| r.focus_node == ex("bob"))
        .unwrap();
    assert_eq!(bob.severity.as_str(), sh::WARNING);
    assert_eq!(bob.source_constraint, Some(ex("AdultRule")));
    assert_eq!(
        bob.source_constraint_component.as_str(),
        "http://www.w3.org/ns/shacl#SPARQLConstraintComponent"
    );
    assert_eq!(
        bob.result_path.as_ref().unwrap().to_string(),
        "<http://ex/age>"
    );
    assert_eq!(
        bob.value.as_ref().unwrap().to_string(),
        "\"12\"^^<http://www.w3.org/2001/XMLSchema#integer>"
    );
    assert_eq!(bob.messages.len(), 1);
    assert_eq!(
        bob.messages[0].value(),
        "Age 12 of http://ex/bob is under 18"
    );
    assert_eq!(bob.messages[0].language(), Some("en"));
    assert!(!bob.generated_message);

    // The constraint appears in both serialisations.
    assert!(
        report
            .to_turtle()
            .contains("sh:sourceConstraint <http://ex/AdultRule>")
    );
    assert!(
        report
            .to_json()
            .contains("\"sourceConstraint\":{\"type\":\"iri\",\"value\":\"http://ex/AdultRule\"}")
    );
}

#[test]
fn the_message_of_a_solution_wins_then_the_constraint_then_the_shape() {
    let shape = |constraint: &str| {
        format!(
            "ex:S a sh:NodeShape ; sh:targetNode ex:bob ; sh:message 'from the shape' ;
                sh:sparql [ {constraint} ] ."
        )
    };
    let all = shape(
        "sh:message 'from the constraint' ;
         sh:select 'SELECT $this ?message WHERE { BIND (\"from the query\" AS ?message) }'",
    );
    assert_eq!(messages(&run(&all, PEOPLE).unwrap()), ["from the query"]);
    let declared = shape("sh:message 'from the constraint' ; sh:select 'SELECT $this WHERE { }'");
    assert_eq!(
        messages(&run(&declared, PEOPLE).unwrap()),
        ["from the constraint"]
    );
    let inherited = shape("sh:select 'SELECT $this WHERE { }'");
    assert_eq!(
        messages(&run(&inherited, PEOPLE).unwrap()),
        ["from the shape"]
    );

    // Without any, a message is generated, unless that is switched off.
    let bare = "ex:S a sh:NodeShape ; sh:targetNode ex:bob ; sh:sparql ex:Rule .
        ex:Rule sh:select 'SELECT $this WHERE { }' .";
    let report = run(bare, PEOPLE).unwrap();
    assert!(report.results[0].generated_message);
    assert_eq!(
        messages(&report),
        ["The node is reported by SPARQL constraint <http://ex/Rule>"]
    );
    let silent = validate(
        &graph(PEOPLE),
        &Shapes::compile(&graph(bare)),
        &Options {
            default_messages: false,
            ..Options::default()
        },
    )
    .unwrap();
    assert!(silent.results[0].messages.is_empty());
}

#[test]
fn blank_focus_nodes_give_the_same_results_as_core() {
    // The same rule three ways: Core, a SPARQL constraint, a component.
    let core = "ex:S a sh:NodeShape ; sh:targetClass ex:Person ;
        sh:property [ sh:path ex:age ; sh:minInclusive 10 ] .";
    let sparql = "ex:S a sh:NodeShape ; sh:targetClass ex:Person ;
        sh:sparql [ sh:select 'SELECT $this ?value WHERE { $this ex:age ?value FILTER (?value < 10) }' ] .";
    let component = "ex:MinAge a sh:ConstraintComponent ; sh:parameter [ sh:path ex:minAge ] ;
            sh:validator [ sh:ask 'ASK { FILTER ($value >= $minAge) }' ] .
        ex:S a sh:NodeShape ; sh:targetClass ex:Person ;
            sh:property [ sh:path ex:age ; ex:minAge 10 ] .";
    let expected = run(core, PEOPLE).unwrap();
    assert_eq!(focus_nodes(&expected), ["_", "kid"]);
    for shapes in [sparql, component] {
        let report = run(shapes, PEOPLE).unwrap();
        assert_eq!(focus_nodes(&report), focus_nodes(&expected), "{shapes}");
        let values = |r: &ValidationReport| -> Vec<String> {
            r.results
                .iter()
                .map(|r| r.value.as_ref().map(Term::to_string).unwrap_or_default())
                .collect()
        };
        assert_eq!(values(&report), values(&expected), "{shapes}");
        // The blank focus node is the node of the data graph.
        let anon = graph(PEOPLE);
        let blank = report
            .results
            .iter()
            .find(|r| r.focus_node.is_blank_node())
            .unwrap();
        assert!(!anon.objects(&blank.focus_node, "http://ex/age").is_empty());
    }
}

#[test]
fn property_shapes_substitute_their_path() {
    // Who is known by someone younger than 10?
    let shapes = "ex:S a sh:PropertyShape ; sh:targetClass ex:Person ;
        sh:path [ sh:inversePath ex:knows ] ;
        sh:sparql [ sh:select '''SELECT $this ?value
            WHERE { $this $PATH ?value . ?value ex:age ?age FILTER (?age < 10) }''' ] ;
        sh:sparql [ sh:select 'SELECT $this WHERE { $this $PATH ?who . ?who ex:age 30 }' ] .";
    let report = run(shapes, PEOPLE).unwrap();
    assert_eq!(focus_nodes(&report), ["_", "bob"]);
    for result in &report.results {
        assert_eq!(
            result.result_path.as_ref().unwrap().to_string(),
            "^<http://ex/knows>"
        );
    }
    let anon = report
        .results
        .iter()
        .find(|r| r.focus_node.is_blank_node())
        .unwrap();
    assert_eq!(anon.value, Some(ex("kid")));
    // A property shape has no single value node to fall back on.
    let bob = report
        .results
        .iter()
        .find(|r| r.focus_node == ex("bob"))
        .unwrap();
    assert_eq!(bob.value, None);
}

#[test]
fn sparql_constraints_take_part_in_conformance_checks() {
    let minor = "ex:Minor a sh:NodeShape ;
        sh:sparql [ sh:select 'SELECT $this WHERE { $this ex:age ?age FILTER (?age >= 18) }' ] .";
    let knows_minors = format!(
        "{minor} ex:S a sh:NodeShape ; sh:targetNode ex:ann, ex:kid ;
            sh:property [ sh:path ex:knows ; sh:node ex:Minor ] ."
    );
    assert!(run(&knows_minors, PEOPLE).unwrap().conforms);
    let knows_adults = format!(
        "{minor} ex:S a sh:NodeShape ; sh:targetNode ex:ann, ex:kid ;
            sh:property [ sh:path ex:knows ; sh:not ex:Minor ] ."
    );
    assert_eq!(
        focus_nodes(&run(&knows_adults, PEOPLE).unwrap()),
        ["ann", "kid"]
    );
}

#[test]
fn a_failure_solution_or_a_refused_query_is_a_failure() {
    let shape = |select: &str| {
        format!("ex:S a sh:NodeShape ; sh:targetNode ex:bob ; sh:sparql [ sh:select '{select}' ] .")
    };
    let failure = run(&shape("SELECT $this (true AS ?failure) WHERE { }"), PEOPLE).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::Sparql);
    assert_eq!(failure.focus_node(), Some(&ex("bob")));
    // false is not a failure, and the solution is still a result.
    let report = run(&shape("SELECT $this (false AS ?failure) WHERE { }"), PEOPLE).unwrap();
    assert_eq!(report.results.len(), 1);

    for select in [
        "SELECT ?that WHERE { ?that ex:age ?age }",
        "SELECT $this WHERE { $this ex:age ?age MINUS { $this ex:age 12 } }",
        "SELECT $this WHERE { VALUES $this { ex:bob } }",
        "SELECT $this WHERE { BIND (ex:bob AS $this) }",
        "SELECT $this WHERE { $this ex:age ?age",
        "ASK { $this ex:age ?age }",
        "SELECT $this WHERE { $this unknown:age ?age }",
    ] {
        let failure = run(&shape(select), PEOPLE).unwrap_err();
        assert_eq!(
            failure.kind(),
            FailureKind::IllFormedShapesGraph,
            "{select}"
        );
        assert_eq!(failure.shape(), Some(&ex("S")), "{select}");
    }

    // Functions declared in the shapes graph are a later milestone.
    let failure = run(
        &shape("SELECT $this WHERE { BIND (ex:double(1) AS ?x) }"),
        PEOPLE,
    )
    .unwrap_err();
    assert_eq!(failure.kind(), FailureKind::Unsupported);

    // A shape that is never used does not stop validation, but is listed.
    let unused = "ex:Unused a sh:NodeShape ; sh:sparql [ sh:select 'SELECT nonsense' ] .";
    assert!(run(unused, PEOPLE).unwrap().conforms);
    let diagnostics = Shapes::compile(&graph(unused)).diagnostics();
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].message.contains("not a valid SPARQL query"));
    assert!(!diagnostics[0].unsupported);
}

#[test]
fn prefixes_come_from_the_named_graph_or_the_ontology() {
    // No `ex:` here: the declarations are the test's subject.
    let turtle = |body: &str| {
        io::parse_turtle(
            &format!(
                "@prefix sh: <http://www.w3.org/ns/shacl#> .
                 @prefix owl: <http://www.w3.org/2002/07/owl#> .
                 {body}"
            ),
            None,
        )
        .unwrap()
    };
    let data = turtle("<http://ex/bob> <http://ex/age> 12 .");
    let shape = |prefixes: &str, extra: &str| {
        turtle(&format!(
            "<http://ex/S> a sh:NodeShape ; sh:targetNode <http://ex/bob> ;
                sh:sparql [ {prefixes} sh:select 'SELECT $this WHERE {{ $this ex:age 12 }}' ] .
             {extra}"
        ))
    };
    let check = |shapes: &Graph| validate(&data, &Shapes::compile(shapes), &Options::default());
    let declaration = "sh:declare [ sh:prefix 'ex' ; sh:namespace 'http://ex/' ]";

    // Named with sh:prefixes, directly or through owl:imports.
    let direct = shape(
        "sh:prefixes <http://g> ;",
        &format!("<http://g> {declaration} ."),
    );
    assert_eq!(check(&direct).unwrap().results.len(), 1);
    let imported = shape(
        "sh:prefixes <http://g> ;",
        &format!("<http://g> owl:imports <http://base> . <http://base> {declaration} ."),
    );
    assert_eq!(check(&imported).unwrap().results.len(), 1);

    // Without sh:prefixes: only what an ontology or shapes graph declares.
    let ontology = shape("", &format!("<http://g> a owl:Ontology ; {declaration} ."));
    assert_eq!(check(&ontology).unwrap().results.len(), 1);
    let untyped = shape("", &format!("<http://g> {declaration} ."));
    assert_eq!(
        check(&untyped).unwrap_err().kind(),
        FailureKind::IllFormedShapesGraph
    );

    // One prefix, two namespaces.
    let conflict = shape(
        "sh:prefixes <http://g> ;",
        &format!(
            "<http://g> {declaration} ; sh:declare [ sh:prefix 'ex' ; sh:namespace 'http://other/' ] ."
        ),
    );
    let failure = check(&conflict).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::IllFormedShapesGraph);
    assert!(failure.message().contains("two namespaces"));
}

#[test]
fn components_bind_their_parameters() {
    let component = "ex:Range a sh:ConstraintComponent ;
            sh:message 'Outside {$min}..{?max}' ;
            sh:parameter [ sh:path ex:min ] ;
            sh:parameter [ sh:path ex:max ; sh:optional true ] ;
            sh:validator [ sh:ask
                'ASK { FILTER ($value >= $min && (!bound($max) || $value <= $max)) }' ] .";
    let shapes = format!(
        "{component}
        ex:Bounded a sh:NodeShape ; sh:targetClass ex:Person ;
            sh:property [ sh:path ex:age ; ex:min 5 ; ex:max 20 ] .
        ex:Open a sh:NodeShape ; sh:targetClass ex:Person ;
            sh:property [ sh:path ex:age ; ex:min 5 ] .
        ex:Incomplete a sh:NodeShape ; sh:targetClass ex:Person ;
            sh:property [ sh:path ex:age ; ex:max 1 ] ."
    );
    let report = run(&shapes, PEOPLE).unwrap();
    // Bounded: ann (30) and the blank node (3). Open: the blank node.
    // Incomplete has no value for the mandatory parameter: no constraint.
    assert_eq!(focus_nodes(&report), ["_", "_", "ann"]);
    assert_eq!(
        messages(&report),
        ["Outside 5..20", "Outside 5..20", "Outside 5..{?max}"]
    );
    for result in &report.results {
        assert_eq!(
            result.source_constraint_component.as_str(),
            "http://ex/Range"
        );
        assert_eq!(result.source_constraint, None);
        assert!(result.value.is_some());
    }
}

#[test]
fn a_component_with_one_parameter_makes_a_constraint_per_value() {
    let shapes = "ex:Not a sh:ConstraintComponent ; sh:parameter [ sh:path ex:isNot ] ;
            sh:validator [ sh:ask 'ASK { FILTER ($value != $isNot) }' ] .
        ex:S a sh:NodeShape ; sh:targetClass ex:Person ;
            sh:property [ sh:path ex:age ; ex:isNot 30, 12, 99 ] .";
    let report = run(shapes, PEOPLE).unwrap();
    assert_eq!(focus_nodes(&report), ["ann", "bob"]);
    // Without a message anywhere, one is generated from the parameters.
    assert_eq!(
        messages(&report),
        [
            "Value does not satisfy constraint component <http://ex/Not> (isNot = 12)",
            "Value does not satisfy constraint component <http://ex/Not> (isNot = 30)"
        ]
    );
}

#[test]
fn a_component_is_validated_with_the_validator_for_the_kind_of_shape() {
    let shapes = "ex:C a sh:ConstraintComponent ; sh:parameter [ sh:path ex:flag ] ;
            sh:nodeValidator [ sh:message 'node' ; sh:select
                'SELECT $this WHERE { $this ex:age ?age FILTER (?age > 20) }' ] ;
            sh:propertyValidator [ sh:message 'property' ; sh:select
                'SELECT $this ?value WHERE { $this $PATH ?value FILTER (?value < 10) }' ] .
        ex:Node a sh:NodeShape ; sh:targetClass ex:Person ; ex:flag true .
        ex:Property a sh:PropertyShape ; sh:targetClass ex:Person ; sh:path ex:age ; ex:flag true .";
    let report = run(shapes, PEOPLE).unwrap();
    assert_eq!(focus_nodes(&report), ["_", "ann", "kid"]);
    assert_eq!(messages(&report), ["node", "property", "property"]);

    // Only a property validator: node shapes ignore the constraint.
    let property_only = "ex:C a sh:ConstraintComponent ; sh:parameter [ sh:path ex:flag ] ;
            sh:propertyValidator [ sh:select 'SELECT $this WHERE { }' ] .
        ex:Node a sh:NodeShape ; sh:targetClass ex:Person ; ex:flag true .";
    assert!(run(property_only, PEOPLE).unwrap().conforms);
}

#[test]
fn a_broken_component_makes_the_shapes_that_use_it_fail() {
    let cases = [
        // A parameter named like a variable the validators use.
        ("sh:parameter [ sh:path ex:value ]", "ex:value 1"),
        // No mandatory parameter.
        ("sh:parameter [ sh:path ex:a ; sh:optional true ]", "ex:a 1"),
        // Two parameters with the same local name.
        (
            "sh:parameter [ sh:path ex:a ] , [ sh:path <http://other/a> ]",
            "ex:a 1 ; <http://other/a> 2",
        ),
        // Two values for one parameter of a component that has several.
        (
            "sh:parameter [ sh:path ex:a ] , [ sh:path ex:b ]",
            "ex:a 1, 2 ; ex:b 3",
        ),
    ];
    for (parameters, usage) in cases {
        let shapes = format!(
            "ex:C a sh:ConstraintComponent ; {parameters} ;
                sh:validator [ sh:ask 'ASK {{ }}' ] .
            ex:S a sh:NodeShape ; sh:targetNode ex:bob ; {usage} ."
        );
        let failure = run(&shapes, PEOPLE).unwrap_err();
        assert_eq!(
            failure.kind(),
            FailureKind::IllFormedShapesGraph,
            "{parameters}"
        );
    }
    // The validator's query is checked with the parameters as pre-bound.
    let shapes = "ex:C a sh:ConstraintComponent ; sh:parameter [ sh:path ex:a ] ;
            sh:validator [ sh:ask 'ASK { BIND (1 AS ?a) }' ] .
        ex:S a sh:NodeShape ; sh:targetNode ex:bob ; ex:a 1 .";
    let failure = run(shapes, PEOPLE).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::IllFormedShapesGraph);
    assert!(failure.message().contains("$a"));
}

#[test]
fn select_expressions_compute_targets_values_and_deactivation() {
    // Targets: the query runs without a focus node.
    let targets = "ex:S a sh:NodeShape ;
        sh:targetNode [ sh:select 'SELECT ?p WHERE { ?p ex:age ?age FILTER (?age < 10) }' ] ;
        sh:property [ sh:path ex:knows ; sh:maxCount 0 ] .";
    assert_eq!(focus_nodes(&run(targets, PEOPLE).unwrap()), ["kid"]);

    // Values: the focus node is pre-bound. STR() of a blank node is an
    // error, so the blank node has no value.
    let length = "ex:S a sh:PropertyShape ; sh:targetClass ex:Person ; sh:path ex:iriLength ;
        sh:values [ sh:sparqlExpr 'STRLEN(STR($this))' ] ;
        sh:maxInclusive 12 .";
    let report = run(length, PEOPLE).unwrap();
    assert_eq!(focus_nodes(&report), ["ann", "bob", "kid"]);
    assert!(
        report.results[0]
            .value
            .as_ref()
            .unwrap()
            .to_string()
            .starts_with("\"13\"")
    );
    let values = "ex:S a sh:PropertyShape ; sh:targetClass ex:Person ; sh:path ex:ageNextYear ;
        sh:values [ sh:select 'SELECT (?age + 1 AS ?next) WHERE { $this ex:age ?age }' ] ;
        sh:maxInclusive 10 .";
    let report = run(values, PEOPLE).unwrap();
    assert_eq!(focus_nodes(&report), ["ann", "bob"]);
    let ann = report
        .results
        .iter()
        .find(|r| r.focus_node == ex("ann"))
        .unwrap();
    assert!(
        ann.value
            .as_ref()
            .unwrap()
            .to_string()
            .starts_with("\"31\"")
    );

    // Deactivation per focus node.
    let deactivated = "ex:S a sh:NodeShape ; sh:targetClass ex:Person ;
        sh:deactivated [ sh:sparqlExpr 'EXISTS { $this ex:knows ?someone }' ] ;
        sh:property [ sh:path ex:age ; sh:minInclusive 18 ] .";
    assert_eq!(
        focus_nodes(&run(deactivated, PEOPLE).unwrap()),
        ["_", "bob"]
    );

    // A select expression projects exactly one variable.
    let two = "ex:S a sh:NodeShape ; sh:class ex:Person ;
        sh:targetNode [ sh:select 'SELECT ?a ?b WHERE { ?a ex:knows ?b }' ] .";
    assert_eq!(
        run(two, PEOPLE).unwrap_err().kind(),
        FailureKind::IllFormedShapesGraph
    );
}
