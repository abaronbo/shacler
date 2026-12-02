//! Inference rules beyond what the W3C suite pins down: which failure a
//! broken rule gives, the limits, what queries see, rule sets, and how
//! rules feed validation.
//!
//! Most of these rules are SPARQL rules; what a build without the `sparql`
//! feature does with rules is checked in `engine.rs`.

#![cfg(feature = "sparql")]

use shacl_rs::rdf::named;
use shacl_rs::{Failure, FailureKind, Graph, Options, Shapes, Term, infer, io, validate};

const PREFIXES: &str = "@prefix sh: <http://www.w3.org/ns/shacl#> .
@prefix shnex: <http://www.w3.org/ns/shacl-node-expr#> .
@prefix sparql: <http://www.w3.org/ns/sparql#> .
@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
@prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
@prefix ex: <http://ex/> .
ex: a sh:ShapesGraph ; sh:declare [ sh:prefix \"ex\" ; sh:namespace \"http://ex/\" ] ,
    [ sh:prefix \"sh\" ; sh:namespace \"http://www.w3.org/ns/shacl#\" ] ,
    [ sh:prefix \"rdf\" ; sh:namespace \"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" ] .\n";

const DATA_PREFIXES: &str = "@prefix ex: <http://ex/> .
@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
@prefix sh: <http://www.w3.org/ns/shacl#> .\n";

fn shapes(body: &str) -> Graph {
    io::parse_turtle(&format!("{PREFIXES}{body}"), None).expect("valid Turtle")
}

fn data(body: &str) -> Graph {
    io::parse_turtle(&format!("{DATA_PREFIXES}{body}"), None).expect("valid Turtle")
}

/// The triples as sorted lines, with the example namespace cut off.
fn lines(graph: &Graph) -> Vec<String> {
    let mut lines: Vec<String> = graph
        .triples()
        .map(|t| t.to_string().replace("http://ex/", ""))
        .collect();
    lines.sort();
    lines
}

fn run_with(
    shapes_body: &str,
    data_body: &str,
    options: &Options,
    rule_sets: &[&str],
) -> Result<Vec<String>, Failure> {
    let rule_sets: Vec<_> = rule_sets
        .iter()
        .map(|local| named(&format!("http://ex/{local}")))
        .collect();
    infer(
        &data(data_body),
        &Shapes::compile(&shapes(shapes_body)),
        options,
        &rule_sets,
    )
    .map(|inferred| lines(&inferred))
}

fn run(shapes_body: &str, data_body: &str) -> Result<Vec<String>, Failure> {
    run_with(shapes_body, data_body, &Options::default(), &[])
}

fn failure(shapes_body: &str, data_body: &str) -> Failure {
    run(shapes_body, data_body).expect_err("the rules should fail")
}

const THINGS: &str = "ex:a a ex:Thing ; ex:n 1 . ex:b a ex:Thing ; ex:n 2 .";

#[test]
fn infers_only_what_the_data_graph_lacks() {
    let inferred = run(
        "ex:S a sh:NodeShape ; sh:targetClass ex:Thing ;
           sh:rule [ a sh:TripleRule ; sh:predicate rdf:type ; sh:object ( ex:Thing ex:Item ) ] .",
        THINGS,
    )
    .unwrap();
    assert_eq!(
        inferred,
        [
            "<a> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <Item>",
            "<b> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <Item>",
        ]
    );
}

#[test]
fn a_shape_with_rules_still_validates() {
    let shapes = Shapes::compile(&shapes(
        "ex:S a sh:NodeShape ; sh:targetClass ex:Thing ;
           sh:property [ sh:path ex:n ; sh:maxInclusive 1 ] ;
           sh:rule [ a sh:TripleRule ; sh:predicate ex:seen ; sh:object true ] .",
    ));
    assert!(shapes.diagnostics().is_empty());
    let report = validate(&data(THINGS), &shapes, &Options::default()).unwrap();
    assert_eq!(report.results.len(), 1);
}

#[test]
fn a_rule_that_cannot_be_executed_is_a_rule_failure() {
    for (name, rule, needle) in [
        (
            "unknown type",
            "ex:R a ex:ScriptRule .",
            "none of its rule types",
        ),
        ("no type", "ex:R ex:p 1 .", "none of its rule types"),
        (
            "processor",
            "ex:R a sh:TripleRule ; sh:predicate ex:p ; sh:object 1 ; sh:ruleProcessor \"other\" .",
            "rule processor",
        ),
        (
            "processor of a rule set",
            "ex:R a sh:TripleRule ; sh:predicate ex:p ; sh:object 1 .
             ex:Set a sh:RuleSet ; sh:ruleProcessor ex:Other .",
            "rule processor",
        ),
        (
            "parameter without a value",
            "ex:T a sh:SPARQLRuleTemplate ; rdfs:subClassOf sh:Rule ;
               sh:parameter [ sh:path ex:property ] ;
               sh:construct \"CONSTRUCT { $this $property true } WHERE {}\" .
             ex:R a ex:T .",
            "no value for <http://ex/property>",
        ),
    ] {
        let failure = failure(
            &format!("ex:S a sh:NodeShape ; sh:targetClass ex:Thing ; sh:rule ex:R . {rule}"),
            THINGS,
        );
        assert_eq!(failure.kind(), FailureKind::Rule, "{name}: {failure}");
        assert!(failure.message().contains(needle), "{name}: {failure}");
    }
}

#[test]
fn a_rule_that_breaks_a_syntax_rule_is_ill_formed() {
    for (name, rule, needle) in [
        (
            "query syntax",
            "ex:R a sh:SPARQLRule ; sh:construct \"CONSTRUCT { $this ex:p 1 } WHERE {\" .",
            "not a valid SPARQL query",
        ),
        (
            "not a CONSTRUCT query",
            "ex:R a sh:SPARQLRule ; sh:construct \"SELECT $this WHERE { $this ex:n ?n }\" .",
            "must be a CONSTRUCT query",
        ),
        (
            "two queries",
            "ex:R a sh:SPARQLRule ; sh:construct \"CONSTRUCT {} WHERE {}\" , \"CONSTRUCT { } WHERE { }\" .",
            "exactly one sh:construct",
        ),
        (
            "MINUS with a pre-bound variable",
            "ex:R a sh:SPARQLRule ; sh:construct \"CONSTRUCT { $this ex:p 1 } WHERE { $this ex:n ?n MINUS { $this ex:n 1 } }\" .",
            "MINUS",
        ),
        (
            "layer",
            "ex:R a sh:TripleRule ; sh:predicate ex:p ; sh:object 1 ; sh:layer \"first\" .",
            "sh:layer",
        ),
        (
            "two orders",
            "ex:R a sh:TripleRule ; sh:predicate ex:p ; sh:object 1 ; sh:order 1 , 2 .",
            "sh:order",
        ),
        (
            "deactivated",
            "ex:R a sh:TripleRule ; sh:predicate ex:p ; sh:object 1 ; sh:deactivated \"yes\" .",
            "sh:deactivated",
        ),
        (
            "condition",
            "ex:R a sh:TripleRule ; sh:predicate ex:p ; sh:object 1 ; sh:condition 5 .",
            "sh:condition",
        ),
        (
            "expression",
            "ex:R a sh:TripleRule ; sh:predicate ex:p ; sh:object [ ex:noFunction 1 ] .",
            "sh:object",
        ),
        (
            "two objects",
            "ex:R a sh:TripleRule ; sh:predicate ex:p ; sh:object 1 , 2 .",
            "sh:object",
        ),
    ] {
        let failure = failure(
            &format!("ex:S a sh:NodeShape ; sh:targetClass ex:Thing ; sh:rule ex:R . {rule}"),
            THINGS,
        );
        assert_eq!(
            failure.kind(),
            FailureKind::IllFormedShapesGraph,
            "{name}: {failure}"
        );
        assert!(failure.message().contains(needle), "{name}: {failure}");
        assert!(
            failure.message().contains("http://ex/R"),
            "{name}: {failure}"
        );
    }
}

#[test]
fn a_deactivated_rule_is_not_looked_at() {
    let inferred = run(
        "ex:S a sh:NodeShape ; sh:targetClass ex:Thing ; sh:rule ex:R , ex:Broken , ex:Unknown .
         ex:R a sh:TripleRule ; sh:predicate ex:seen ; sh:object true ; sh:deactivated false .
         ex:Broken a sh:SPARQLRule ; sh:construct \"CONSTRUCT {\" ; sh:deactivated true .
         ex:Unknown a ex:ScriptRule ; sh:ruleProcessor \"other\" ; sh:deactivated true .",
        "ex:a a ex:Thing .",
    )
    .unwrap();
    assert_eq!(inferred.len(), 1);
}

#[test]
fn an_evaluation_failure_of_a_rule_names_the_rule_and_the_focus_node() {
    let failure = failure(
        "ex:S a sh:NodeShape ; sh:targetClass ex:Thing ; sh:rule ex:R .
         ex:R a sh:TripleRule ; sh:predicate ex:p ;
           sh:object [ sparql:divide ( [ shnex:pathValues ex:n ] 0 ) ] .",
        "ex:a a ex:Thing ; ex:n 1 .",
    );
    assert_eq!(failure.kind(), FailureKind::NodeExpression, "{failure}");
    assert!(
        failure.message().starts_with("rule <http://ex/R>"),
        "{failure}"
    );
    assert_eq!(failure.focus_node(), Some(&named("http://ex/a").into()));
}

#[test]
fn a_global_triple_rule_has_no_focus_node() {
    // Without a focus node, a missing position is the empty list.
    assert!(
        run(
            "ex:R a sh:TripleRule ; sh:predicate ex:p ; sh:object 1 .",
            THINGS
        )
        .unwrap()
        .is_empty()
    );
    let failure = failure(
        "ex:R a sh:TripleRule ; sh:subject ex:s ; sh:predicate ex:p ;
           sh:object [ shnex:pathValues ex:n ] .",
        THINGS,
    );
    assert_eq!(failure.kind(), FailureKind::NodeExpression, "{failure}");
}

#[test]
fn rules_that_never_stop_reach_a_limit() {
    let endless = "ex:R a sh:SPARQLRule ;
        sh:construct \"CONSTRUCT { ?fresh ex:next ?node } WHERE { ?node a ex:Thing BIND (BNODE() AS ?fresh) }\" .";
    let options = Options {
        max_rule_iterations: 5,
        ..Options::default()
    };
    let failure = run_with(endless, THINGS, &options, &[]).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::ResourceLimit, "{failure}");
    assert!(
        failure.message().contains("max_rule_iterations"),
        "{failure}"
    );

    let options = Options {
        max_inferred_triples: 7,
        ..Options::default()
    };
    let failure = run_with(endless, THINGS, &options, &[]).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::ResourceLimit, "{failure}");
    assert!(
        failure.message().contains("max_inferred_triples"),
        "{failure}"
    );

    // The same rule, executed once, is fine.
    let once = endless.replace("a sh:SPARQLRule ;", "a sh:SPARQLRule ; sh:runOnce true ;");
    assert_eq!(run(&once, THINGS).unwrap().len(), 2);
}

#[test]
fn a_recursive_rule_runs_to_its_fixpoint() {
    let chain: String = (0..40)
        .map(|i| format!("ex:n{i} ex:next ex:n{} .\n", i + 1))
        .collect();
    let inferred = run(
        "ex:R a sh:SPARQLRule ; sh:construct
           \"CONSTRUCT { ?a ex:reaches ?c } WHERE { { ?a ex:next ?c } UNION { ?a ex:reaches ?b . ?b ex:next ?c } }\" .",
        &chain,
    )
    .unwrap();
    assert_eq!(inferred.len(), 41 * 40 / 2);
}

#[test]
fn the_template_can_use_a_prebound_variable_no_pattern_binds() {
    // Also for a focus node that is a blank node.
    let data = data("[] a ex:Thing ; ex:n 1 .");
    let shapes = Shapes::compile(&shapes(
        "ex:S a sh:NodeShape ; sh:targetClass ex:Thing ; sh:rule
           [ a sh:SPARQLRule ; sh:runOnce true ;
             sh:construct \"CONSTRUCT { $this ex:seen true . [] ex:about $this } WHERE {}\" ] .",
    ));
    let inferred = infer(&data, &shapes, &Options::default(), &[]).unwrap();
    let focus = data
        .subjects(shacl_rs::vocab::rdf::TYPE, &named("http://ex/Thing").into())
        .pop()
        .unwrap();
    assert!(focus.is_blank_node());
    assert_eq!(inferred.len(), 2);
    assert_eq!(inferred.objects(&focus, "http://ex/seen").len(), 1);
    assert_eq!(inferred.subjects("http://ex/about", &focus).len(), 1);
}

#[test]
fn a_global_rule_is_not_held_to_the_limits_of_prebinding() {
    let inferred = run(
        "ex:R a sh:SPARQLRule ; sh:construct
           \"CONSTRUCT { ?s ex:big true } WHERE { ?s ex:n ?PATH MINUS { ?s ex:n 1 } VALUES ?this { 1 2 } }\" .",
        THINGS,
    )
    .unwrap();
    assert_eq!(
        inferred,
        ["<b> <big> \"true\"^^<http://www.w3.org/2001/XMLSchema#boolean>"]
    );
}

#[test]
fn queries_read_the_base_graph_as_a_named_graph() {
    let inferred = run(
        "ex:First a sh:SPARQLRule ; sh:construct \"CONSTRUCT { ex:new a ex:Thing } WHERE {}\" .
         ex:Second a sh:SPARQLRule ; sh:layer 1 ; sh:construct \"\"\"
           CONSTRUCT { ?all ex:in ex:Evaluation . ?old ex:in ?graph }
           WHERE { { ?all a ex:Thing } UNION { GRAPH ?graph { ?old a ex:Thing } } }\"\"\" .",
        "ex:a a ex:Thing .",
    )
    .unwrap();
    assert_eq!(
        inferred,
        [
            "<a> <in> <Evaluation>",
            "<a> <in> <urn:graph:base>",
            "<new> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <Thing>",
            "<new> <in> <Evaluation>",
        ]
    );
}

#[test]
fn now_is_the_same_in_every_rule() {
    let rule = |name: &str, layer: usize| {
        format!(
            "ex:{name} a sh:SPARQLRule ; sh:layer {layer} ; sh:construct
               \"CONSTRUCT {{ ?s ex:{name} ?now }} WHERE {{ ?s a ex:Thing BIND (NOW() AS ?now) FILTER (NOW() = ?now) }}\" ."
        )
    };
    let rules: String = (0..6).map(|i| rule(&format!("at{i}"), i)).collect();
    let inferred = infer(
        &data(THINGS),
        &Shapes::compile(&shapes(&rules)),
        &Options::default(),
        &[],
    )
    .unwrap();
    assert_eq!(inferred.len(), 12);
    let times: std::collections::HashSet<Term> = inferred.triples().map(|t| t.object).collect();
    assert_eq!(times.len(), 1, "{times:?}");
}

#[test]
fn temporary_triples_go_with_their_annotations() {
    let inferred = run(
        "ex:Mark a sh:SPARQLRule ; sh:runOnce true ; sh:construct \"\"\"
           CONSTRUCT {
             ?s ex:temp ?n . ?r rdf:reifies ?t ; sh:tempTriple true ; ex:why ex:Mark .
             ?s ex:kept ?n . ?k rdf:reifies ?u ; sh:tempTriple false ; ex:why ex:Mark .
             ?b rdf:reifies ?base ; sh:tempTriple true .
           } WHERE {
             ?s ex:n ?n
             BIND (TRIPLE(?s, ex:temp, ?n) AS ?t) BIND (BNODE() AS ?r)
             BIND (TRIPLE(?s, ex:kept, ?n) AS ?u) BIND (BNODE() AS ?k)
             BIND (TRIPLE(?s, ex:n, ?n) AS ?base) BIND (IRI(CONCAT(STR(?s), '-mark')) AS ?b)
           }\"\"\" .
         ex:Use a sh:SPARQLRule ; sh:layer 1 ; sh:construct
           \"CONSTRUCT { ?s ex:copy ?n } WHERE { ?s ex:temp ?n }\" .",
        "ex:a ex:n 1 .",
    )
    .unwrap();
    let without_blank: Vec<&String> = inferred.iter().filter(|l| !l.starts_with("_:")).collect();
    assert_eq!(
        without_blank,
        [
            // A triple of the base graph is not an inferred triple, so it
            // is not a temporary one; what is said about it stays.
            "<a-mark> <http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies> <<( <a> <n> \"1\"^^<http://www.w3.org/2001/XMLSchema#integer> )>>",
            "<a-mark> <http://www.w3.org/ns/shacl#tempTriple> \"true\"^^<http://www.w3.org/2001/XMLSchema#boolean>",
            "<a> <copy> \"1\"^^<http://www.w3.org/2001/XMLSchema#integer>",
            "<a> <kept> \"1\"^^<http://www.w3.org/2001/XMLSchema#integer>",
        ]
    );
    // The reifier of the kept triple, with its three statements.
    assert_eq!(inferred.len(), 4 + 3);
}

#[test]
fn derived_values_are_there_for_the_layer_only() {
    let shapes_body = "ex:S a sh:NodeShape ; sh:targetClass ex:Thing ;
           sh:property [ sh:path ex:double ; sh:defaultValue 0 ;
             sh:values [ sparql:multiply ( [ shnex:pathValues ex:n ] 2 ) ] ] ;
           sh:rule ex:Copy , ex:Late .
         ex:Copy a sh:SPARQLRule ; sh:expectedPredicate ex:double ; sh:construct
           \"CONSTRUCT { $this ex:copy ?d } WHERE { $this ex:double ?d }\" .
         ex:Late a sh:SPARQLRule ; sh:layer 1 ; sh:construct
           \"CONSTRUCT { $this ex:late ?d } WHERE { $this ex:double ?d }\" .";
    let inferred = run(shapes_body, "ex:a a ex:Thing ; ex:n 4 . ex:b a ex:Thing .").unwrap();
    assert_eq!(
        inferred,
        [
            "<a> <copy> \"8\"^^<http://www.w3.org/2001/XMLSchema#integer>",
            "<b> <copy> \"0\"^^<http://www.w3.org/2001/XMLSchema#integer>",
        ]
    );
    // A deactivated property shape derives nothing.
    let deactivated = shapes_body.replace("sh:defaultValue 0 ;", "sh:deactivated true ;");
    assert!(
        run(&deactivated, "ex:a a ex:Thing ; ex:n 4 .")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn conditions_and_deactivated_shapes_select_the_focus_nodes() {
    let inferred = run(
        "ex:Small a sh:NodeShape ; sh:property [ sh:path ex:n ; sh:maxInclusive 1 ] .
         ex:S a sh:NodeShape ; sh:targetClass ex:Thing ; sh:rule ex:R .
         ex:Off a sh:NodeShape ; sh:targetNode ex:c ; sh:deactivated true ; sh:rule ex:R .
         ex:R a sh:TripleRule ; sh:predicate ex:small ; sh:object true ; sh:condition ex:Small .",
        "ex:a a ex:Thing ; ex:n 1 . ex:b a ex:Thing ; ex:n 2 . ex:c ex:n 0 .",
    )
    .unwrap();
    assert_eq!(
        inferred,
        ["<a> <small> \"true\"^^<http://www.w3.org/2001/XMLSchema#boolean>"]
    );

    // A condition that cannot be checked fails the rule.
    let failure = failure(
        "ex:Broken a sh:NodeShape ; sh:property [ sh:path ex:n ; sh:minCount \"one\" ] .
         ex:S a sh:NodeShape ; sh:targetClass ex:Thing ; sh:rule
           [ a sh:TripleRule ; sh:predicate ex:p ; sh:object 1 ; sh:condition ex:Broken ] .",
        THINGS,
    );
    assert_eq!(
        failure.kind(),
        FailureKind::IllFormedShapesGraph,
        "{failure}"
    );
}

const RULE_SETS: &str =
    "ex:S a sh:NodeShape ; sh:targetClass ex:Thing ; sh:rule ex:One , ex:Two , ex:Three .
     ex:One a sh:TripleRule ; sh:predicate ex:one ; sh:object true .
     ex:Two a sh:TripleRule ; sh:predicate ex:two ; sh:object true .
     ex:Three a sh:TripleRule ; sh:predicate ex:three ; sh:object true .
     ex:Ones a sh:RuleSet ; sh:hasRule ex:One .
     ex:Twos a sh:RuleSet ; sh:hasRule ex:Two ; sh:includesRuleSet ex:Ones , ex:Loop .
     ex:Loop a sh:RuleSet ; sh:includesRuleSet ex:Twos .";

#[test]
fn a_rule_set_selects_its_rules_and_those_it_includes() {
    let predicates = |rule_sets: &[&str]| -> Vec<String> {
        run_with(
            RULE_SETS,
            "ex:a a ex:Thing .",
            &Options::default(),
            rule_sets,
        )
        .unwrap()
        .iter()
        .map(|line| line.split(' ').nth(1).unwrap().to_owned())
        .collect()
    };
    assert_eq!(predicates(&[]), ["<one>", "<three>", "<two>"]);
    assert_eq!(predicates(&["Ones"]), ["<one>"]);
    assert_eq!(predicates(&["Twos"]), ["<one>", "<two>"]);
    assert_eq!(predicates(&["Loop", "Ones"]), ["<one>", "<two>"]);

    let failure = run_with(RULE_SETS, "", &Options::default(), &["S"]).unwrap_err();
    assert_eq!(
        failure.kind(),
        FailureKind::IllFormedShapesGraph,
        "{failure}"
    );
    assert!(failure.message().contains("not a rule set"), "{failure}");
}

#[test]
fn entailment_runs_the_rules_before_validation() {
    let shapes_body = |entailment: &str| {
        format!(
            "ex: sh:entailment {entailment} .
             {RULE_SETS}
             ex:Check a sh:NodeShape ; sh:targetClass ex:Thing ;
               sh:property [ sh:path ex:one ; sh:minCount 1 ] ,
                 [ sh:path ex:three ; sh:maxCount 0 ] ."
        )
    };
    let data = data("ex:a a ex:Thing .");
    let report = |entailment: &str| {
        validate(
            &data,
            &Shapes::compile(&shapes(&shapes_body(entailment))),
            &Options::default(),
        )
    };
    // Only the rule set: ex:one is inferred, ex:three is not.
    assert!(report("ex:Ones").unwrap().conforms);
    assert!(report("ex:Ones , ex:Twos").unwrap().conforms);
    // All rules: ex:three is inferred too.
    let all = report("sh:RulesEntailment").unwrap();
    assert_eq!(all.results.len(), 1);
    assert_eq!(
        report("ex:Ones , sh:RulesEntailment")
            .unwrap()
            .results
            .len(),
        1
    );
    // The data graph is not changed.
    assert_eq!(data.len(), 1);

    let unknown = report("<http://www.w3.org/ns/entailment/RDFS>").unwrap_err();
    assert_eq!(unknown.kind(), FailureKind::Unsupported, "{unknown}");
    // A failure of the rules is a failure of the validation.
    let broken = validate(
        &data,
        &Shapes::compile(&shapes(
            "ex: sh:entailment sh:RulesEntailment . ex:S sh:rule ex:R . ex:R a ex:ScriptRule .",
        )),
        &Options::default(),
    )
    .unwrap_err();
    assert_eq!(broken.kind(), FailureKind::Rule, "{broken}");
}

#[test]
fn validating_one_node_uses_the_entailment_too() {
    let shapes = Shapes::compile(&shapes(&format!(
        "ex: sh:entailment ex:Ones .
         {RULE_SETS}
         ex:Check a sh:NodeShape ; sh:property [ sh:path ex:one ; sh:minCount 1 ] ,
           [ sh:path ex:two ; sh:minCount 1 ] ."
    )));
    let report = shacl_rs::validate_node(
        &data("ex:a a ex:Thing ."),
        &shapes,
        &Options::default(),
        &named("http://ex/a").into(),
        &named("http://ex/Check").into(),
    )
    .unwrap();
    assert_eq!(report.results.len(), 1);
    assert_eq!(
        report.results[0]
            .result_path
            .as_ref()
            .map(ToString::to_string),
        Some("<http://ex/two>".to_owned())
    );
}

#[test]
fn without_entailment_rules_do_not_run_during_validation() {
    let report = validate(
        &data("ex:a a ex:Thing ."),
        &Shapes::compile(&shapes(&format!(
            "{RULE_SETS} ex:Check a sh:NodeShape ; sh:targetClass ex:Thing ;
               sh:property [ sh:path ex:one ; sh:minCount 1 ] ; sh:rule ex:Unknown .
             ex:Unknown a ex:ScriptRule ."
        ))),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(report.results.len(), 1);
}

#[test]
fn a_rule_with_several_types_uses_one_that_works() {
    let inferred = run(
        "ex:T a sh:SPARQLRuleTemplate ; rdfs:subClassOf sh:Rule ;
           sh:parameter [ sh:path ex:property ] , [ sh:path ex:value ; sh:optional true ] ;
           sh:construct \"CONSTRUCT { $this $property ?v } WHERE { BIND (COALESCE($value, 0) AS ?v) }\" .
         ex:Sub rdfs:subClassOf ex:T .
         ex:S a sh:NodeShape ; sh:targetNode ex:a ; sh:rule ex:R , ex:Q .
         ex:R a ex:Sub , ex:ScriptRule ; ex:property ex:p ; ex:value 5 .
         ex:Q a ex:T ; ex:property ex:q .",
        "",
    )
    .unwrap();
    assert_eq!(
        inferred,
        [
            "<a> <p> \"5\"^^<http://www.w3.org/2001/XMLSchema#integer>",
            "<a> <q> \"0\"^^<http://www.w3.org/2001/XMLSchema#integer>",
        ]
    );
}
