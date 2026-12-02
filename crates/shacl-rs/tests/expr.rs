//! Node expressions beyond what the W3C suite pins down: how they work in
//! the places a shape can use them, derived values, syntax errors, limits,
//! and functions declared in the shapes graph.

use shacl_rs::rdf::named;
use shacl_rs::{
    Failure, FailureKind, Graph, Options, Shapes, Term, ValidationReport, evaluate, io, validate,
};

const PREFIXES: &str = "@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix shnex: <http://www.w3.org/ns/shacl-node-expr#> .
@prefix sparql: <http://www.w3.org/ns/sparql#> .
@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
@prefix ex: <http://ex/> .\n";

const PEOPLE: &str = "ex:ann a ex:Person ; ex:age 30 ; ex:knows ex:bob , ex:kid .
    ex:bob a ex:Person ; ex:age 12 .
    ex:kid a ex:Child ; ex:age 7 .
    ex:Child rdfs:subClassOf ex:Person .";

fn graph(body: &str) -> Graph {
    io::parse_turtle(&format!("{PREFIXES}{body}"), None).expect("valid Turtle")
}

fn ex(local: &str) -> Term {
    named(&format!("http://ex/{local}")).into()
}

fn run(shapes: &str, data: &str) -> Result<ValidationReport, Failure> {
    validate(
        &graph(data),
        &Shapes::compile(&graph(shapes)),
        &Options::default(),
    )
}

/// The focus nodes of a report, as local names.
fn focus_nodes(report: &ValidationReport) -> Vec<String> {
    let mut nodes: Vec<String> = report
        .results
        .iter()
        .map(|r| r.focus_node.to_string().replace("http://ex/", ""))
        .collect();
    nodes.sort();
    nodes
}

/// Evaluates the expression `ex:test ex:is <expression>` of a graph that is
/// both the shapes graph and the data graph.
fn eval_in(
    body: &str,
    expression: &str,
    focus: Option<&Term>,
    scope: &[(&str, Term)],
) -> Result<Vec<String>, Failure> {
    let graph = graph(&format!("{body}\nex:test ex:is {expression} ."));
    let node = graph.object(&ex("test"), "http://ex/is").expect("ex:is");
    let scope: Vec<(String, Term)> = scope
        .iter()
        .map(|(name, term)| ((*name).to_owned(), term.clone()))
        .collect();
    let expression = Shapes::compile(&graph).expression(&node)?;
    let output = evaluate(&graph, &expression, &Options::default(), focus, &scope)?;
    Ok(output
        .iter()
        .map(|t| t.to_string().replace("http://ex/", ""))
        .collect())
}

fn eval(expression: &str) -> Result<Vec<String>, Failure> {
    eval_in(PEOPLE, expression, None, &[])
}

fn kind(result: Result<Vec<String>, Failure>) -> FailureKind {
    result.expect_err("a failure").kind()
}

#[test]
fn expressions_work_where_a_shape_takes_one() {
    // Targets: the adults, computed without a focus node.
    let adults = "ex:Adult a sh:NodeShape ; sh:property [ sh:path ex:age ; sh:minInclusive 18 ] .
        ex:S a sh:NodeShape ; sh:property [ sh:path ex:knows ; sh:maxCount 0 ] ;
            sh:targetNode [ shnex:nodes [ shnex:instancesOf ex:Person ] ;
                            shnex:filterShape ex:Adult ] .";
    assert_eq!(focus_nodes(&run(adults, PEOPLE).unwrap()), ["<ann>"]);

    // Deactivation, decided per focus node.
    let deactivated = "ex:S a sh:NodeShape ; sh:targetClass ex:Person ;
        sh:deactivated [ shnex:exists [ shnex:pathValues ex:knows ] ] ;
        sh:property [ sh:path ex:age ; sh:minInclusive 18 ] .";
    assert_eq!(
        focus_nodes(&run(deactivated, PEOPLE).unwrap()),
        ["<bob>", "<kid>"]
    );

    // Derived values are value nodes of the property shape.
    let values = "ex:S a sh:PropertyShape ; sh:targetClass ex:Person ; sh:path ex:friendCount ;
        sh:values [ shnex:count [ shnex:pathValues ex:knows ] ] ; sh:maxInclusive 1 .";
    let report = run(values, PEOPLE).unwrap();
    assert_eq!(focus_nodes(&report), ["<ann>"]);
    assert_eq!(
        report.results[0].value.as_ref().unwrap().to_string(),
        "\"2\"^^<http://www.w3.org/2001/XMLSchema#integer>"
    );
}

#[cfg(feature = "sparql")]
#[test]
fn expression_constraints_see_the_value_and_the_focus_node() {
    let shapes = "ex:S a sh:PropertyShape ; sh:targetClass ex:Person ; sh:path ex:knows ;
        sh:expression [ sparql:greater-than (
            [ shnex:pathValues ex:age ]
            [ shnex:pathValues ex:age ; shnex:focusNode [ shnex:var 'value' ] ] ) ] .";
    // Everybody ann knows is younger than ann.
    assert!(run(shapes, PEOPLE).unwrap().conforms);
    let report = run(shapes, &format!("{PEOPLE} ex:bob ex:knows ex:ann .")).unwrap();
    assert_eq!(focus_nodes(&report), ["<bob>"]);
    let result = &report.results[0];
    assert_eq!(result.value, Some(ex("ann")));
    assert_eq!(
        result.source_constraint_component.as_str(),
        shacl_rs::vocab::sh::EXPRESSION_CC
    );
    assert!(result.messages[0].value().contains("expression"));

    // The results graph describes the expression: the blank node at
    // sh:sourceConstraint comes with the triples that were under it.
    let constraint = result
        .source_constraint
        .clone()
        .expect("a source constraint");
    assert!(constraint.is_blank_node());
    let results = report.to_graph();
    let arguments = results
        .object(&constraint, "http://www.w3.org/ns/sparql#greater-than")
        .expect("the copied function call");
    assert_eq!(
        results.list(&arguments).map(|members| members.len()),
        Some(2)
    );

    // Anything but exactly ( true ) is a result; a failure is a failure.
    let never = "ex:S a sh:NodeShape ; sh:targetNode ex:ann ; sh:expression [ shnex:exists [] ] .";
    assert_eq!(run(never, PEOPLE).unwrap().results.len(), 1);
    let failing = "ex:S a sh:NodeShape ; sh:targetNode ex:ann ;
        sh:expression [ shnex:instancesOf 42 ] .";
    assert_eq!(
        run(failing, PEOPLE).unwrap_err().kind(),
        FailureKind::NodeExpression
    );
}

#[test]
fn node_by_expression_checks_the_shapes_it_computes() {
    let shapes = "ex:Adult a sh:NodeShape ; sh:property [ sh:path ex:age ; sh:minInclusive 18 ] .
        ex:S a sh:NodeShape ; sh:targetNode ex:ann , ex:bob ;
            sh:nodeByExpression [ shnex:pathValues ( rdf:type ex:shape ) ] .";
    // The data says which shape goes with a class.
    let report = run(shapes, &format!("{PEOPLE} ex:Person ex:shape ex:Adult .")).unwrap();
    assert_eq!(focus_nodes(&report), ["<bob>"]);
    let result = &report.results[0];
    assert_eq!(result.source_constraint, Some(ex("Adult")));
    assert_eq!(result.details.len(), 1, "why bob is not an adult");
    assert!(result.messages[0].value().contains("http://ex/Adult"));

    // What the expression produces must be the IRI of a shape.
    let no_shape = "ex:S a sh:NodeShape ; sh:targetNode ex:ann ;
        sh:nodeByExpression [ shnex:pathValues ex:age ] .";
    let failure = run(no_shape, PEOPLE).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::IllFormedShapesGraph);
    assert!(failure.message().contains("not the IRI of a shape"));
}

#[test]
fn path_values_include_what_property_shapes_derive() {
    // ex:label is derived for persons; ex:nick has a default.
    let shapes = "ex:Person a sh:ShapeClass ;
            sh:property [ sh:path ex:label ; sh:values [ shnex:concat ( 'label of' [ shnex:var 'focusNode' ] ) ] ] ;
            sh:property ex:nick .
        ex:nick a sh:PropertyShape ; sh:path ex:nick ; sh:defaultValue 'none' .";
    let body = format!("{PEOPLE} {shapes} ex:bob ex:nick 'bobby' . ex:rock ex:age 1 .");
    let values = |property: &str, focus: &str| {
        eval_in(
            &body,
            &format!("[ shnex:pathValues ex:{property} ]"),
            Some(&ex(focus)),
            &[],
        )
        .unwrap()
    };
    assert_eq!(values("label", "ann"), ["\"label of\"", "<ann>"]);
    // Through the class hierarchy.
    assert_eq!(values("label", "kid"), ["\"label of\"", "<kid>"]);
    // The default only applies where there is no value.
    assert_eq!(values("nick", "ann"), ["\"none\""]);
    assert_eq!(values("nick", "bob"), ["\"bobby\""]);
    // Not for a node the shape has nothing to say about.
    assert!(values("label", "rock").is_empty());
    assert!(values("nick", "rock").is_empty());
}

#[test]
fn sets_come_out_in_a_stable_order() {
    assert_eq!(
        eval("[ shnex:instancesOf ex:Person ]").unwrap(),
        ["<ann>", "<bob>", "<kid>"]
    );
    assert_eq!(
        eval_in(
            PEOPLE,
            "[ shnex:pathValues ex:knows ]",
            Some(&ex("ann")),
            &[]
        )
        .unwrap(),
        ["<bob>", "<kid>"]
    );
    assert_eq!(
        eval("[ shnex:nodes [ shnex:nodesMatching [ sh:class ex:Person ] ] ; shnex:limit 2 ]")
            .unwrap(),
        ["<ann>", "<bob>"]
    );
}

#[test]
fn an_expression_that_needs_a_focus_node_fails_without_one() {
    for expression in [
        "[ shnex:var 'focusNode' ]",
        "[ shnex:pathValues ex:knows ]",
        "[ shnex:flatMap [ shnex:pathValues ex:knows ] ]",
        "[ shnex:findFirst [ sh:nodeKind sh:IRI ] ]",
        "[ shnex:matchAll [ sh:nodeKind sh:IRI ] ]",
    ] {
        assert_eq!(
            kind(eval(expression)),
            FailureKind::NodeExpression,
            "{expression}"
        );
        assert!(
            eval_in(PEOPLE, expression, Some(&ex("ann")), &[]).is_ok(),
            "{expression}"
        );
    }
    // An expression that brings its own nodes does not need one.
    assert_eq!(
        eval("[ shnex:nodes ( ex:ann ) ; shnex:flatMap [ shnex:pathValues ex:age ] ]")
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn malformed_expressions_are_ill_formed() {
    for (expression, needle) in [
        ("[ ex:unknown 1 ]", "not a node expression"),
        ("[ shnex:count 1 ; shnex:sum 1 ]", "more than one function"),
        ("[ shnex:count 1 ; ex:extra 2 ]", "does not have"),
        ("[ shnex:count 1 , 2 ]", "more than one value"),
        ("[ shnex:limit 2 ]", "needs shnex:nodes"),
        ("[ shnex:nodes ( 1 ) ; shnex:limit -1 ]", "non-negative"),
        ("[ shnex:nodes ( 1 ) ; shnex:limit 'two' ]", "non-negative"),
        ("[ shnex:nodes ( 1 ) ]", "not a node expression"),
        ("[ shnex:if true ]", "shnex:then or shnex:else"),
        ("[ shnex:var 1 ]", "non-empty string"),
        ("[ shnex:arg 'zero' ]", "shnex:arg"),
        ("[ shnex:concat 1 ]", "well-formed list"),
        ("[ shnex:pathValues 1 ]", "property path"),
        (
            "[ shnex:nodes ( 1 ) ; shnex:filterShape 1 ]",
            "must be a shape",
        ),
        ("[ shnex:conformsToShape ( ex:ann ) ]", "two arguments"),
        ("( 1 [ shnex:count 1 ] )", "list expression"),
    ] {
        let failure = eval(expression).expect_err(expression);
        assert_eq!(
            failure.kind(),
            FailureKind::IllFormedShapesGraph,
            "{expression}"
        );
        assert!(
            failure.message().contains(needle),
            "{expression}: {}",
            failure.message()
        );
    }
    // rdf:type on an expression is tolerated.
    assert_eq!(
        eval("[ a shnex:CountExpression ; shnex:count ( 1 2 ) ]").unwrap(),
        ["\"2\"^^<http://www.w3.org/2001/XMLSchema#integer>"]
    );
}

#[test]
fn an_expression_that_contains_itself_is_ill_formed() {
    let cyclic = io::parse_ntriples(
        "_:a <http://www.w3.org/ns/shacl-node-expr#count> _:b .
         _:b <http://www.w3.org/ns/shacl-node-expr#distinct> _:a .
         <http://ex/test> <http://ex/is> _:a .",
    )
    .unwrap();
    let node = cyclic.object(&ex("test"), "http://ex/is").unwrap();
    let failure = Shapes::compile(&cyclic).expression(&node).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::IllFormedShapesGraph);
    assert!(failure.message().contains("contains itself"));
}

const FUNCTIONS: &str = "ex:loop a sh:ListParameterExpressionFunction ;
        sh:bodyExpression [ ex:loop ( [ shnex:arg 0 ] ) ] .
    ex:LoopExpression a sh:NamedParameterExpressionFunction ;
        sh:parameter [ sh:path ex:around ; sh:keyParameter true ] ;
        sh:bodyExpression [ ex:around [ shnex:arg ex:around ] ] .
    ex:broken a sh:ListParameterExpressionFunction ; sh:bodyExpression [ ex:nothing 1 ] .
    ex:second a sh:ListParameterExpressionFunction ; sh:bodyExpression [ shnex:arg 1 ] .
    ex:Wrap a sh:NamedParameterExpressionFunction ;
        sh:parameter [ sh:path ex:wrap ; sh:keyParameter true ] , [ sh:path ex:with ] ;
        sh:bodyExpression [ shnex:concat ( [ shnex:arg ex:with ] [ shnex:arg ex:wrap ] [ shnex:arg ex:with ] ) ] .";

fn call(expression: &str) -> Result<Vec<String>, Failure> {
    eval_in(FUNCTIONS, expression, Some(&ex("ann")), &[])
}

#[test]
fn custom_functions_are_called_with_their_arguments() {
    assert_eq!(call("[ ex:second ( 1 2 ) ]").unwrap().len(), 1);
    assert!(call("[ ex:second ( 1 ) ]").unwrap().is_empty());
    assert_eq!(
        call("[ ex:wrap ( 1 2 ) ; ex:with '|' ]").unwrap(),
        [
            "\"|\"",
            "\"1\"^^<http://www.w3.org/2001/XMLSchema#integer>",
            "\"2\"^^<http://www.w3.org/2001/XMLSchema#integer>",
            "\"|\""
        ]
    );
    // A parameter the function does not declare is a mistake.
    let failure = call("[ ex:wrap 1 ; ex:without 2 ]").unwrap_err();
    assert_eq!(failure.kind(), FailureKind::IllFormedShapesGraph);
}

#[test]
fn a_function_that_calls_itself_ends_in_a_failure() {
    // In a thread with the default stack of a spawned thread, the limit has
    // to be reached before the stack is.
    for expression in ["[ ex:loop ( 1 ) ]", "[ ex:around 1 ]"] {
        let failure = call(expression).unwrap_err();
        assert_eq!(failure.kind(), FailureKind::ResourceLimit, "{expression}");
    }
}

#[test]
fn a_broken_function_fails_when_it_is_called() {
    let failure = call("[ ex:broken () ]").unwrap_err();
    assert_eq!(failure.kind(), FailureKind::IllFormedShapesGraph);
    assert!(failure.message().contains("http://ex/broken"));
    // The rest of the graph is not affected.
    assert_eq!(call("[ ex:second ( 1 2 ) ]").unwrap().len(), 1);
}

#[test]
fn a_function_declaration_must_be_usable() {
    // A key parameter cannot be the key of a built-in function, and a named
    // parameter function needs a key.
    for declaration in [
        "ex:F a sh:NamedParameterExpressionFunction ; sh:bodyExpression 1 ;
            sh:parameter [ sh:path shnex:count ; sh:keyParameter true ] , [ sh:path ex:f ; sh:keyParameter true ] .",
        "ex:F a sh:NamedParameterExpressionFunction ; sh:bodyExpression 1 ;
            sh:parameter [ sh:path ex:f ] , [ sh:path ex:g ; sh:keyParameter true ] ;
            sh:bodyExpression 2 .",
    ] {
        // Neither the key that could be registered nor the other one
        // gives a usable call.
        for expression in ["[ ex:f 1 ]", "[ ex:g 1 ]"] {
            assert_eq!(
                kind(eval_in(declaration, expression, None, &[])),
                FailureKind::IllFormedShapesGraph,
                "{declaration}: {expression}"
            );
        }
    }
    // A declaration without a body describes a built-in function and does
    // not shadow anything.
    let documented = "shnex:count a sh:NamedParameterExpressionFunction ; sh:parameter [ sh:path shnex:count ; sh:keyParameter true ] .";
    assert_eq!(
        eval_in(documented, "[ shnex:count ( 1 2 ) ]", None, &[]).unwrap(),
        ["\"2\"^^<http://www.w3.org/2001/XMLSchema#integer>"]
    );
}

#[cfg(feature = "sparql")]
mod with_sparql {
    use super::*;

    #[test]
    fn only_evaluation_failures_are_errors_to_a_sparql_function() {
        // coalesce skips an argument whose evaluation fails...
        assert_eq!(
            call("[ sparql:coalesce ( [ shnex:instancesOf 1 ] 'ok' ) ]").unwrap(),
            ["\"ok\""]
        );
        // ...but not one that cannot be evaluated at all.
        assert_eq!(
            kind(call("[ sparql:coalesce ( [ ex:broken () ] 'ok' ) ]")),
            FailureKind::IllFormedShapesGraph
        );
        assert_eq!(
            kind(call("[ sparql:coalesce ( [ ex:loop ( 1 ) ] 'ok' ) ]")),
            FailureKind::ResourceLimit
        );
    }

    #[test]
    fn sparql_functions_check_their_arguments() {
        for (expression, needle) in [
            ("[ sparql:abs ( 1 2 ) ]", "takes 1 arguments"),
            ("[ sparql:substr ( 'a' ) ]", "takes 2 to 3 arguments"),
            ("[ sparql:nope ( 1 ) ]", "not a SPARQL function"),
            (
                "[ sh:select 'SELECT ?a ?b WHERE { ?a ?p ?b }' ]",
                "exactly one variable",
            ),
            (
                "[ sh:select 'SELECT ?a WHERE {' ]",
                "not a valid SPARQL query",
            ),
            ("[ sparql:abs 1 ; sparql:ceil 1 ]", "more than one function"),
        ] {
            let failure = eval(expression).expect_err(expression);
            assert_eq!(
                failure.kind(),
                FailureKind::IllFormedShapesGraph,
                "{expression}"
            );
            assert!(failure.message().contains(needle), "{}", failure.message());
        }
        // Blank nodes go in and come out as the nodes they are.
        let data = "ex:holder ex:has [ ex:p 1 ] .";
        assert_eq!(
            eval_in(
                data,
                "[ sparql:isBlank ( [ shnex:pathValues ex:has ] ) ]",
                Some(&ex("holder")),
                &[]
            )
            .unwrap(),
            ["\"true\"^^<http://www.w3.org/2001/XMLSchema#boolean>"]
        );
        assert_eq!(
            eval_in(
                data,
                "[ shnex:pathValues ex:p ; shnex:focusNode [ shnex:min [ shnex:pathValues ex:has ] ] ]",
                Some(&ex("holder")),
                &[]
            )
            .unwrap(),
            ["\"1\"^^<http://www.w3.org/2001/XMLSchema#integer>"]
        );
    }

    #[test]
    fn aggregates_and_ordering_follow_sparql() {
        let integer = |n: i32| format!("\"{n}\"^^<http://www.w3.org/2001/XMLSchema#integer>");
        assert_eq!(eval("[ shnex:sum ( 1 2 3 ) ]").unwrap(), [integer(6)]);
        assert_eq!(
            kind(eval("[ shnex:sum ( 1 'two' ) ]")),
            FailureKind::NodeExpression
        );
        assert_eq!(eval("[ shnex:max ( 1 10 9 ) ]").unwrap(), [integer(10)]);
        // People by age, youngest first; and the other way round.
        let by_age = "[ shnex:nodes [ shnex:instancesOf ex:Person ] ; shnex:orderBy [ shnex:pathValues ex:age ] DESC ]";
        assert_eq!(
            eval(&by_age.replace("DESC", "")).unwrap(),
            ["<kid>", "<bob>", "<ann>"]
        );
        assert_eq!(
            eval(&by_age.replace("DESC", "; shnex:desc true")).unwrap(),
            ["<ann>", "<bob>", "<kid>"]
        );
        // Nodes with the same key keep their order.
        assert_eq!(
            eval("[ shnex:nodes ( ex:c ex:a ex:b ) ; shnex:orderBy 1 ]").unwrap(),
            ["<c>", "<a>", "<b>"]
        );
    }

    #[test]
    fn select_expressions_see_the_scope() {
        let seven = Term::from(shacl_rs::Literal::from(7));
        // A scope variable is pre-bound under its name.
        assert_eq!(
            eval_in(
                PEOPLE,
                "[ sh:select 'SELECT ?who WHERE { ?who <http://ex/age> $age }' ]",
                None,
                &[("age", seven.clone())]
            )
            .unwrap(),
            ["<kid>"]
        );
        // It cannot also be assigned by the query, be called "this", or
        // have a name that is no variable name.
        for (expression, name) in [
            ("[ sh:sparqlExpr '$age + 1' ]", "this"),
            ("[ sh:sparqlExpr '$age + 1' ]", "not a name"),
            (
                "[ sh:select 'SELECT ?age WHERE { BIND (1 AS ?age) }' ]",
                "age",
            ),
            (
                "[ sh:select 'SELECT ?age WHERE { VALUES ?age { 1 } }' ]",
                "age",
            ),
        ] {
            let result = eval_in(PEOPLE, expression, None, &[(name, seven.clone())]);
            assert!(
                matches!(
                    result.as_ref().map_err(Failure::kind),
                    Err(FailureKind::NodeExpression | FailureKind::Sparql)
                ),
                "{expression} with ${name}: {result:?}"
            );
        }
        // In an expression constraint, the value node is $value.
        let shapes = "ex:S a sh:PropertyShape ; sh:targetClass ex:Person ; sh:path ex:age ;
            sh:expression [ sh:sparqlExpr '$value >= 10' ] .";
        assert_eq!(focus_nodes(&run(shapes, PEOPLE).unwrap()), ["<kid>"]);
        // The arguments of a named parameter function have IRIs as keys,
        // which a query cannot name.
        let named_function = "ex:Twice a sh:NamedParameterExpressionFunction ;
            sh:parameter [ sh:path ex:twice ; sh:keyParameter true ] ;
            sh:bodyExpression [ sh:sparqlExpr '2 * 2' ] .";
        assert_eq!(
            kind(eval_in(named_function, "[ ex:twice 2 ]", None, &[])),
            FailureKind::NodeExpression
        );
    }

    const QUERY_FUNCTIONS: &str = "ex:double a sh:ListParameterExpressionFunction ;
            sh:bodyExpression [ sparql:multiply ( [ shnex:arg 0 ] 2 ) ] .
        ex:orElse a sh:ListParameterExpressionFunction ;
            sh:parameter [ sh:path shnex:arg0 ; sh:optional true ] ;
            sh:bodyExpression [ sparql:coalesce ( [ shnex:arg 0 ] [ shnex:arg 1 ] ) ] .
        ex:quadruple a sh:ListParameterExpressionFunction ;
            sh:bodyExpression [ sh:sparqlExpr 'ex:double(ex:double($arg0))' ; sh:prefixes ex: ] .
        ex:forever a sh:ListParameterExpressionFunction ;
            sh:bodyExpression [ sh:sparqlExpr 'ex:forever($arg0)' ; sh:prefixes ex: ] .
        ex:kaputt a sh:ListParameterExpressionFunction ; sh:bodyExpression [ ex:nothing 1 ] .
        ex: sh:declare [ sh:prefix 'ex' ; sh:namespace 'http://ex/'^^xsd:anyURI ] .";

    fn query(expression: &str) -> Result<Vec<String>, Failure> {
        eval_in(
            QUERY_FUNCTIONS,
            &format!("[ sh:sparqlExpr '{expression}' ; sh:prefixes ex: ]"),
            None,
            &[],
        )
    }

    #[test]
    fn queries_can_call_the_functions_a_shapes_graph_declares() {
        let integer = |n: i32| format!("\"{n}\"^^<http://www.w3.org/2001/XMLSchema#integer>");
        assert_eq!(query("ex:double(21)").unwrap(), [integer(42)]);
        // A function whose body is a query that calls functions.
        assert_eq!(query("ex:quadruple(2)").unwrap(), [integer(8)]);
        // An argument in error is an error of the call, unless its
        // parameter is optional: then the function runs without it.
        assert!(query("ex:double(1/0)").unwrap().is_empty());
        assert_eq!(query("ex:orElse(1/0, 5)").unwrap(), [integer(5)]);
        assert_eq!(query("ex:orElse(4, 5)").unwrap(), [integer(4)]);
        assert!(query("ex:orElse(4, 1/0)").unwrap().is_empty());
        // A blank node cannot be an argument.
        assert!(query("ex:double(BNODE())").unwrap().is_empty());
        // A function that is not declared is not available.
        assert_eq!(kind(query("ex:missing(1)")), FailureKind::Unsupported);
    }

    #[test]
    fn a_failure_inside_a_called_function_is_not_just_a_sparql_error() {
        // To the query, a call that fails is an unbound value, which
        // COALESCE would hide. A limit that was hit or a broken function
        // must still end the evaluation.
        assert_eq!(
            kind(query("COALESCE(ex:forever(1), 0)")),
            FailureKind::ResourceLimit
        );
        assert_eq!(
            kind(query("COALESCE(ex:kaputt(1), 0)")),
            FailureKind::IllFormedShapesGraph
        );
    }

    #[test]
    fn a_path_can_match_without_a_step_at_a_term_that_is_not_in_the_graph() {
        // rdfs:label is only a predicate here, and ex:nowhere is nowhere.
        let data = "ex:a rdfs:label 'a' ; ex:next ex:b . ex:b ex:next ex:c .";
        let select = |query: &str, focus: &str| {
            eval_in(
                data,
                &format!("[ sh:select \"\"\"PREFIX ex: <http://ex/> PREFIX rdfs: <http://www.w3.org/2000/01/rdf-schema#> {query}\"\"\" ]"),
                Some(&ex(focus)),
                &[],
            )
            .unwrap()
        };
        let labels = "SELECT ?l WHERE { ?p rdfs:subPropertyOf* rdfs:label . ex:a ?p ?l }";
        assert_eq!(select(labels, "a"), ["\"a\""]);
        let reach = "SELECT ?n WHERE { $this ex:next* ?n }";
        assert_eq!(select(reach, "nowhere"), ["<nowhere>"]);
        // A node of the graph is not matched twice.
        assert_eq!(select(reach, "b").len(), 2);
        assert_eq!(select(reach, "c"), ["<c>"]);
        assert_eq!(
            select("SELECT ?n WHERE { ?n ex:next? $this }", "nowhere"),
            ["<nowhere>"]
        );
        assert_eq!(
            select(
                "SELECT ?n WHERE { $this (ex:next*|ex:next?) ?n }",
                "nowhere"
            )
            .len(),
            2,
            "an alternative counts each way of matching"
        );
        // One step is still one step.
        assert!(select("SELECT ?n WHERE { $this ex:next+ ?n }", "nowhere").is_empty());
        assert!(select("SELECT ?n WHERE { $this ex:next*/ex:next ?n }", "nowhere").is_empty());
        // Both ends given.
        let ask = "SELECT ?yes WHERE { $this ex:next* TARGET BIND (true AS ?yes) }";
        assert_eq!(
            select(&ask.replace("TARGET", "ex:nowhere"), "nowhere").len(),
            1
        );
        assert!(select(&ask.replace("TARGET", "ex:elsewhere"), "nowhere").is_empty());
        assert_eq!(select(&ask.replace("TARGET", "ex:c"), "a").len(), 1);
    }
}

/// Without the `sparql` feature, the expressions that are defined by SPARQL
/// are reported as unsupported, and the others work.
#[cfg(not(feature = "sparql"))]
#[test]
fn without_the_sparql_feature_the_sparql_based_functions_are_unsupported() {
    for expression in [
        "[ sparql:abs ( 1 ) ]",
        "[ shnex:sum ( 1 2 ) ]",
        "[ shnex:min ( 1 2 ) ]",
        "[ shnex:nodes ( 2 1 ) ; shnex:orderBy [ shnex:var 'focusNode' ] ]",
        "[ sh:sparqlExpr '1 + 1' ]",
    ] {
        assert_eq!(
            kind(eval(expression)),
            FailureKind::Unsupported,
            "{expression}"
        );
    }
    assert_eq!(
        eval("[ shnex:count [ shnex:distinct ( 1 1 2 ) ] ]").unwrap(),
        ["\"2\"^^<http://www.w3.org/2001/XMLSchema#integer>"]
    );
    assert_eq!(
        eval("[ shnex:nodes [ shnex:instancesOf ex:Person ] ; shnex:filterShape [ sh:class ex:Child ] ]")
            .unwrap(),
        ["<kid>"]
    );
}
