//! SPARQL-RL beyond what the W3C suite pins down: which error a document
//! gives and where, how the abbreviations of the syntax expand, what is not
//! inferred, and the limits.
//!
//! The rules are evaluated on the SPARQL engine; what a build without the
//! `sparql` feature does with a rule set is checked in `engine.rs`.

#![cfg(feature = "sparql")]

use shacl_rs::srl::{ErrorKind, RuleSet, infer};
use shacl_rs::{Failure, FailureKind, Graph, Options, io};

const PREFIXES: &str = "PREFIX : <http://ex/>
PREFIX rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#>
PREFIX xsd: <http://www.w3.org/2001/XMLSchema#>
";

fn rules(body: &str) -> RuleSet {
    RuleSet::parse(&format!("{PREFIXES}{body}"), None).unwrap_or_else(|e| panic!("{body}: {e}"))
}

fn graph(body: &str) -> Graph {
    let prefixes = PREFIXES
        .replace("PREFIX", "@prefix")
        .replace(">\n", "> .\n");
    io::parse_turtle(&format!("{prefixes}{body}"), None).unwrap_or_else(|e| panic!("{body}: {e}"))
}

/// The inference graph as sorted N-Triples lines.
fn inferred(rule_set: &str, data: &str) -> Vec<String> {
    let inferred = infer(&graph(data), &rules(rule_set), &Options::default())
        .unwrap_or_else(|e| panic!("{rule_set}: {e}"));
    io::to_ntriples(&inferred)
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The lines of a graph written as Turtle, for comparing with [`inferred`].
fn lines(turtle: &str) -> Vec<String> {
    io::to_ntriples(&graph(turtle))
        .lines()
        .map(str::to_owned)
        .collect()
}

fn error_kind(document: &str) -> ErrorKind {
    RuleSet::parse(&format!("{PREFIXES}{document}"), None)
        .expect_err(document)
        .kind()
}

#[test]
fn errors_say_which_requirement_is_not_met_and_where() {
    let error =
        RuleSet::parse("PREFIX : <http://ex/>\nRULE { ?s :p } WHERE { }", None).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Syntax);
    assert_eq!(error.position(), Some((2, 14)));
    assert!(error.message().contains("expected a term"), "{error}");
    assert!(
        error
            .to_string()
            .starts_with("syntax error at line 2, column 14")
    );

    let error = RuleSet::parse(
        "PREFIX : <http://ex/>\n\nRULE :broken { ?s :p ?o } WHERE { ?s :p ?x }",
        None,
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotWellFormed);
    assert_eq!(error.position(), None);
    assert!(
        error.message().contains("rule <http://ex/broken> (line 3)")
            && error.message().contains("?o"),
        "{error}"
    );

    let error = RuleSet::parse(
        "PREFIX : <http://ex/>\nRULE { ?s :p 1 } WHERE { ?s :q 1 NOT { ?s :p 1 } }",
        None,
    )
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotStratified);
    assert!(error.message().contains("the rule at line 2"), "{error}");

    // A failure for callers that have one error type.
    assert_eq!(Failure::from(error).kind(), FailureKind::Rule);
}

#[test]
fn the_stages_are_checked_in_order() {
    // Syntax before well-formedness before stratification.
    assert_eq!(
        error_kind("RULE { ?s :p ?z } WHERE { ?s :q 1 } RULE"),
        ErrorKind::Syntax
    );
    assert_eq!(
        error_kind("RULE { ?s :p ?z } WHERE { ?s :q 1 NOT { ?s :p 1 } }"),
        ErrorKind::NotWellFormed
    );
    // IMPORTS is syntax; that it cannot be resolved is reported last.
    let import = "IMPORTS <http://ex/other.srl> RULE { ?s :p 1 } WHERE { ?s :q 1 }";
    let error = RuleSet::parse(&format!("{PREFIXES}{import}"), None).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Imports);
    assert_eq!(Failure::from(error).kind(), FailureKind::Unsupported);
    assert_eq!(
        error_kind("IMPORTS <http://ex/other.srl> RULE { ?s :p ?z } WHERE { ?s :q 1 }"),
        ErrorKind::NotWellFormed
    );
}

#[test]
fn what_the_grammar_leaves_to_the_parser() {
    for document in [
        // No base for a relative IRI reference.
        "RULE { <a> :p 1 } WHERE { }",
        "RULE { :s :p 1 } WHERE { } PREFIX x: <relative/>",
        // A prefix that is not declared, also after it is used.
        "RULE { nope:s :p 1 } WHERE { }",
        // Functions that SPARQL has and SPARQL-RL does not.
        "RULE { } WHERE { ?s :p ?o FILTER(BOUND(?o)) }",
        "RULE { } WHERE { ?s :p ?o SET(?x := COALESCE(?o, 1)) }",
        "RULE { } WHERE { ?s :p ?o SET(?x := RAND()) }",
        "RULE { } WHERE { ?s :p ?o FILTER(MD5(?o) = '') }",
        "RULE { } WHERE { ?s :p ?o FILTER NOT EXISTS { ?s :q ?o } }",
        // The number of arguments of a built-in function.
        "RULE { } WHERE { ?s :p ?o FILTER(STRLEN(?o, 1) > 0) }",
        "RULE { } WHERE { ?s :p ?o SET(?x := NOW(1)) }",
        // SPARQL patterns that rule bodies do not have.
        "RULE { } WHERE { ?s :p ?o OPTIONAL { ?s :q ?x } }",
        "RULE { } WHERE { { ?s :p ?o } UNION { ?s :q ?o } }",
        "RULE { } WHERE { ?s :p* ?o }",
        "RULE { } WHERE { ?s :p|:q ?o }",
        "RULE { } WHERE { ?s !:p ?o }",
        // A path in a head, and an annotation on a path.
        "RULE { ?s ^:p ?o } WHERE { ?s :p ?o }",
        "RULE { } WHERE { ?s :p/:q ?o {| :r 1 |} }",
        // A language tag that is not one, and a string across lines.
        "RULE { :s :p \"x\"@toolongsubtag } WHERE { }",
        "RULE { :s :p \"a\nb\" } WHERE { }",
        // The version label is a short string.
        "VERSION 1.2",
        "VERSION '''1.2'''",
        // Variables in a data block, wherever they are written.
        "DATA { :s :p <<( :a :b ?c )>> }",
        "DATA { << :a ?b :c >> :q 1 }",
        "DATA { :s :p ( 1 ?x ) }",
    ] {
        assert_eq!(error_kind(document), ErrorKind::Syntax, "{document}");
    }
    for document in [
        "VERSION \"1.2\" BASE <http://ex/base/> RULE { <a> :p <../b> } WHERE { }",
        "version '1.2' prefix x: <http://ex/> rule { x:s x:p 1 } where ground { }",
        "RULE { :s :p TRUE, False } WHERE { }",
        "PREFIX : <http://other/> RULE { :s :p 1 } WHERE { }",
        "RULE { :s :p 1 } WHERE { ?s :p ?o FILTER isIRI(?s) FILTER xsd:boolean(?o) }",
        "RULE { :s :p 1 } WHERE { ?s :p ?o . FILTER(?o IN (1, 2) && ?o NOT IN ()) . }",
        "RULE { :s :p 1 } WHERE { ?s (:p/^:q)/a ?o ; ^(:r/:t) ?x }",
        "DATA { :s :p 1 ; ; :q 2 ; }",
        "# only a comment",
    ] {
        RuleSet::parse(&format!("{PREFIXES}{document}"), None)
            .unwrap_or_else(|e| panic!("{document}: {e}"));
    }
    // The base IRI of the caller is used until the document declares one.
    let rule_set = RuleSet::parse(
        "RULE { <a> <p> <b> } WHERE { } BASE <http://other/> RULE { <a> <p> <c> } WHERE { }",
        Some("http://ex/dir/file.srl"),
    )
    .unwrap();
    let inferred = infer(&Graph::new(), &rule_set, &Options::default()).unwrap();
    assert_eq!(
        io::to_ntriples(&inferred).lines().collect::<Vec<_>>(),
        [
            "<http://ex/dir/a> <http://ex/dir/p> <http://ex/dir/b> .",
            "<http://other/a> <http://other/p> <http://other/c> ."
        ]
    );
}

#[test]
fn a_rule_set_knows_its_size_and_prefixes() {
    let rule_set = rules(
        "RULE { ?s :b 1 } WHERE { ?s :a 1 }
         RULE { ?s :c 1 } WHERE { ?s :a 1 NOT { ?s :b 1 } }
         PREFIX : <http://later/>
         DATA { :x :a 1 }",
    );
    assert_eq!(rule_set.len(), 2);
    assert!(!rule_set.is_empty());
    assert_eq!(rule_set.layers(), 2);
    // A prefix that is declared again has its last namespace.
    assert_eq!(rule_set.prefixes().len(), 3);
    assert!(
        rule_set
            .prefixes()
            .contains(&(String::new(), "http://later/".to_owned()))
    );
    let empty = rules("");
    assert!(empty.is_empty());
    assert_eq!(empty.layers(), 0);
    assert!(
        infer(&graph(":a :p 1 ."), &empty, &Options::default())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn paths_are_chains_of_triple_patterns() {
    let data = ":a :p :b . :b :q :c . :c :r :d . :x :p :y .";
    assert_eq!(
        inferred("RULE { ?s :to ?o } WHERE { ?s :p/:q ?o }", data),
        lines(":a :to :c .")
    );
    assert_eq!(
        inferred("RULE { ?s :to ?o } WHERE { ?s ^:q/^:p ?o }", data),
        lines(":c :to :a .")
    );
    // The inverse of a sequence walks it backwards.
    assert_eq!(
        inferred("RULE { ?s :to ?o } WHERE { ?s ^(:p/:q/:r) ?o }", data),
        lines(":d :to :a .")
    );
    assert_eq!(
        inferred("RULE { ?s :to ?o } WHERE { ?s (:p/(:q))/:r ?o }", data),
        lines(":a :to :d .")
    );
    assert_eq!(
        inferred(
            "RULE { ?s :is ?c } WHERE { ?s :kind/a ?c }",
            ":s :kind :k . :k a :C ."
        ),
        lines(":s :is :C .")
    );
}

#[test]
fn abbreviations_expand_as_in_turtle() {
    // Data blocks: the same triples as the Turtle document.
    let written = ":s :p :o ~:r {| :q 1 |} , ( 1 :x ) . << :a :b :c ~:t >> :says [ :n 2 ] .";
    let from_rules = infer(
        &Graph::new(),
        &rules(&format!("DATA {{ {written} }}")),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(from_rules.len(), 11);
    assert_eq!(from_rules.len(), graph(written).len());
    let text = io::to_ntriples(&from_rules);
    for line in [
        "<http://ex/r> <http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies> <<( <http://ex/s> <http://ex/p> <http://ex/o> )>> .",
        "<http://ex/r> <http://ex/q> \"1\"^^<http://www.w3.org/2001/XMLSchema#integer> .",
        "<http://ex/t> <http://www.w3.org/1999/02/22-rdf-syntax-ns#reifies> <<( <http://ex/a> <http://ex/b> <http://ex/c> )>> .",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }

    // An annotation block without a reifier before it makes one, and two
    // blocks make two.
    let two = infer(
        &Graph::new(),
        &rules("DATA { :s :p :o {| :q 1 |} {| :q 2 |} }"),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(two.len(), 5);
    let reifiers: std::collections::HashSet<_> = two
        .with_predicate("http://ex/q")
        .into_iter()
        .map(|(reifier, _)| reifier)
        .collect();
    assert_eq!(reifiers.len(), 2);

    // A blank node label is the same node in all data blocks of a document.
    let shared = infer(
        &Graph::new(),
        &rules("DATA { _:n :p 1 } RULE { } WHERE { } DATA { _:n :q 2 . _:m :q 3 }"),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(shared.len(), 3);
    assert_eq!(
        shared.subjects("http://ex/p", &shared.with_predicate("http://ex/p")[0].1),
        shared
            .with_predicate("http://ex/q")
            .into_iter()
            .filter(|(_, o)| o.to_string().starts_with("\"2\""))
            .map(|(s, _)| s)
            .collect::<Vec<_>>()
    );

    // Patterns: an annotation matches the reifier of the triple.
    let data = ":a :knows :b {| :since 2020 |} . :a :knows :c .";
    assert_eq!(
        inferred(
            "RULE { ?x :year ?y } WHERE { ?x :knows ?z {| :since ?y |} }",
            data
        ),
        lines(":a :year 2020 .")
    );
    assert_eq!(
        inferred(
            "RULE { ?r a :Statement } WHERE { << ?x :knows :b ~?r >> :since ?y }",
            data
        )
        .len(),
        1
    );
    // A collection in a pattern matches a list of that length.
    assert_eq!(
        inferred(
            "RULE { ?s :second ?b } WHERE { ?s :list ( ?a ?b ) }",
            ":s :list ( 1 2 ) . :t :list ( 1 2 3 ) . :u :list ( 1 ) ."
        ),
        lines(":s :second 2 .")
    );
}

#[test]
fn every_solution_has_blank_nodes_of_its_own() {
    // One blank node per solution, shared by the templates of the head.
    let found = infer(
        &graph(":a :p 1 . :b :p 2 ."),
        &rules("RULE { _:n :about ?s ; :value ?v . ?s :note _:n } WHERE { ?s :p ?v }"),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(found.len(), 6);
    let notes = found.with_predicate("http://ex/note");
    assert_eq!(notes.len(), 2);
    assert_ne!(notes[0].1, notes[1].1);
    for (subject, note) in notes {
        assert_eq!(found.objects(&note, "http://ex/about"), vec![subject]);
    }

    // Equal solutions are still two solutions: the blank node of the body
    // matches twice.
    let found = infer(
        &graph(":a :p 1 , 2 ."),
        &rules("RULE { [] :saw ?s } WHERE { ?s :p [] }"),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(found.len(), 2);

    // A blank node label of the head is not the one of the body.
    assert_eq!(
        inferred(
            "RULE { ?s :q ?o } WHERE { ?s :p _:x . _:x :p ?o }",
            ":a :p :b . :b :p :c ."
        ),
        lines(":a :q :c .")
    );
    let found = infer(
        &graph(":a :p :b ."),
        &rules("RULE { _:x :q ?o } WHERE { _:x :p ?o }"),
        &Options::default(),
    )
    .unwrap();
    assert!(found.with_predicate("http://ex/q")[0].0.is_blank_node());
}

#[test]
fn what_is_not_an_rdf_triple_is_not_inferred() {
    // The syntax is symmetric; RDF is not.
    assert_eq!(
        inferred("DATA { 1 :p 2 . <<( :a :b :c )>> :p 3 . :s :p 4 }", ""),
        lines(":s :p 4 .")
    );
    assert_eq!(
        inferred(
            "RULE { ?o :of ?s } WHERE { ?s :p ?o }",
            ":a :p :b , 1 , <<( :x :y :z )>> ."
        ),
        lines(":b :of :a .")
    );
    assert_eq!(
        inferred(
            "RULE { :s ?o :x } WHERE { ?s :p ?o }",
            ":a :p :b , 1 , _:n ."
        ),
        lines(":s :b :x .")
    );
    // A triple term that is not a triple takes its triple with it.
    assert_eq!(
        inferred(
            "RULE { :log :saw <<( ?o :of ?s )>> } WHERE { ?s :p ?o }",
            ":a :p :b , 1 ."
        ),
        lines(":log :saw <<( :b :of :a )>> .")
    );
    // A pattern that no triple can match gives no solutions, and no error.
    assert!(inferred("RULE { :s :p 1 } WHERE { 1 :p ?o }", ":a :p :b .").is_empty());
    assert!(
        inferred(
            "RULE { :s :p 1 } WHERE { <<( :a :b :c )>> ?p ?o }",
            ":a :p :b ."
        )
        .is_empty()
    );
}

#[test]
fn only_what_the_base_graph_lacks_is_inferred() {
    assert!(
        inferred(
            "RULE { ?s :p ?o } WHERE { ?s :p ?o } DATA { :a :p 1 }",
            ":a :p 1 ."
        )
        .is_empty()
    );
    // A rule without a head infers nothing, whatever is in its body.
    assert!(
        inferred(
            "RULE { } WHERE { ?s :p ?o SET(?x := <http://ex/f>(?o)) }",
            ":a :p 1 ."
        )
        .is_empty()
    );
}

#[test]
fn expressions_are_those_of_sparql() {
    let data = ":a :n 1 . :b :n 2 . :c :n 3 . :d :n 'x' .";
    assert_eq!(
        inferred(
            "RULE { ?s a :Small } WHERE { ?s :n ?n FILTER(?n IN (1, 2)) }",
            data
        ),
        lines(":a a :Small . :b a :Small .")
    );
    assert_eq!(
        inferred(
            "RULE { ?s a :Other } WHERE { ?s :n ?n FILTER(?n NOT IN (1, 2)) }",
            data
        ),
        lines(":c a :Other . :d a :Other .")
    );
    // A signed number after an operand is an addition; the precedence is
    // the usual one.
    assert_eq!(
        inferred(
            "RULE { ?s :m ?m } WHERE { ?s :n ?n SET(?m := ?n +1 * 10 -2 + - ?n) FILTER(?n != 'x') }",
            data
        ),
        lines(":a :m 8 . :b :m 8 . :c :m 8 .")
    );
    assert_eq!(
        inferred(
            "RULE { ?s :size ?k } WHERE { ?s :n ?n SET(?k := IF(?n > 1, 'big', 'small')) }",
            data
        ),
        lines(":a :size 'small' . :b :size 'big' . :c :size 'big' .")
    );
    // A cast is called by its IRI.
    assert_eq!(
        inferred(
            "RULE { ?s :km ?k } WHERE { ?s :n ?n SET(?k := xsd:integer(?n * 1.60934)) }",
            data
        ),
        lines(":a :km 1 . :b :km 3 . :c :km 4 .")
    );
    // A triple term in an expression, and the functions that take it apart.
    assert_eq!(
        inferred(
            "RULE { ?s :told <<( ?s :n ?n )>> ; :subject ?x } WHERE {
               ?s :n ?n FILTER(?n = 1)
               SET(?t := <<( ?s :n ?n )>>) FILTER(isTRIPLE(?t)) SET(?x := SUBJECT(?t)) }",
            data
        ),
        lines(":a :told <<( :a :n 1 )>> ; :subject :a .")
    );
}

#[test]
fn a_function_the_engine_does_not_have_is_unsupported() {
    let rule_set = rules("RULE { ?s :q ?x } WHERE { ?s :p ?o SET(?x := :f(?o)) }");
    let failure = infer(&graph(":a :p 1 ."), &rule_set, &Options::default()).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::Unsupported);
    assert!(
        failure.message().contains("the rule at line 4")
            && failure.message().contains("http://ex/f"),
        "{failure}"
    );
}

#[test]
fn now_is_one_moment_for_the_whole_evaluation() {
    let found = infer(
        &graph(":a :p 1 ."),
        &rules(
            "RULE { ?s :first ?t } WHERE { ?s :p 1 SET(?t := NOW()) }
             RULE { ?s :second ?t } WHERE { ?s :first ?x SET(?t := NOW()) }
             RULE { ?s :third ?t } WHERE { ?s :second ?x SET(?t := NOW()) }",
        ),
        &Options::default(),
    )
    .unwrap();
    let moments: std::collections::HashSet<String> = found
        .triples()
        .map(|triple| triple.object.to_string())
        .collect();
    assert_eq!(found.len(), 3);
    assert_eq!(moments.len(), 1, "{moments:?}");
}

#[test]
fn rules_that_run_once_see_the_complete_result_of_what_they_read() {
    // The count is taken after the recursion is complete. The rule that
    // reads the counts is in the layer of the counting rule, which runs
    // before it.
    let rule_set = "RULE { ?x :reaches ?y } WHERE { ?x :next ?y }
         RULE { ?x :reaches ?z } WHERE { ?x :next ?y . ?y :reaches ?z }
         RULE { ?x :count ?n } WHERE { GROUP BY ?x { ?x :reaches ?y } [ ?n := COUNT(*) ] }
         RULE { ?x a :Start } WHERE { ?x :count 3 }";
    assert_eq!(rules(rule_set).layers(), 2);
    let found = inferred(rule_set, ":a :next :b . :b :next :c . :c :next :d .");
    for line in lines(":a :count 3 ; a :Start . :b :count 2 . :c :count 1 .") {
        assert!(found.contains(&line), "{line}");
    }
    assert_eq!(found.len(), 6 + 3 + 1);
}

#[test]
fn a_rule_is_evaluated_again_when_what_it_reads_changes() {
    // Written last rule first, so every rule has to wait for the next one.
    assert_eq!(
        inferred(
            "RULE { ?x :d 1 } WHERE { ?x :c 1 }
             RULE { ?x :c 1 } WHERE { ?x :b 1 }
             RULE { ?x :b 1 } WHERE { ?x :a 1 }",
            ":s :a 1 ."
        ),
        lines(":s :b 1 ; :c 1 ; :d 1 .")
    );
    // A dependency through a variable predicate, a triple term and a blank
    // node of a body, in a cycle of two rules.
    assert_eq!(
        inferred(
            "RULE { ?y ?q ?x } WHERE { ?x ?p ?y . ?p :inverse ?q }
             RULE { ?p :inverse ?q } WHERE { [] :states <<( ?p :inverse ?q )>> }",
            ":a :above :b . :doc :states <<( :above :inverse :below )>> ."
        ),
        lines(":above :inverse :below . :b :below :a .")
    );
    // What a rule that runs once produces is there for the other rules of
    // its layer, whatever the order they are written in.
    assert_eq!(
        inferred(
            "RULE { ?x :big true } WHERE { ?x :double ?n FILTER(?n > 5) }
             RULE { ?x :double ?n } WHERE { ?x :value ?v SET(?n := ?v * 2) }",
            ":a :value 2 . :b :value 3 ."
        ),
        lines(":a :double 4 . :b :double 6 ; :big true .")
    );
}

#[test]
fn a_group_pattern_sees_the_group_keys_and_nothing_else() {
    // The blank node label of the group pattern is not the one outside, so
    // the count is over all values of :q, for every solution.
    assert_eq!(
        inferred(
            "RULE { ?s :n ?n } WHERE { ?s :p _:v GROUP { ?x :q _:v } [ ?n := COUNT(*) ] }",
            ":a :p 1 . :b :q 1 , 2 , 3 ."
        ),
        lines(":a :n 3 .")
    );
    // A key that has a value restricts the pattern to it.
    assert_eq!(
        inferred(
            "RULE { ?s :n ?n } WHERE { ?s a :T GROUP BY ?s { ?s :q ?v } [ ?n := COUNT(DISTINCT ?v) ] }",
            ":a a :T ; :q 1 , 2 . :b a :T ; :q 1 . :c :q 1 , 2 , 3 ."
        ),
        lines(":a :n 2 . :b :n 1 .")
    );
    // Without keys there is one group, also over nothing; a minimum of
    // nothing is an error, which drops the group.
    assert_eq!(
        inferred(
            "RULE { :all :n ?n } WHERE { GROUP { ?s :none ?v } [ ?n := COUNT(*) ] }",
            ":a :p 1 ."
        ),
        lines(":all :n 0 .")
    );
    assert!(
        inferred(
            "RULE { :all :n ?n } WHERE { GROUP { ?s :none ?v } [ ?n := MIN(?v) ] }",
            ":a :p 1 ."
        )
        .is_empty()
    );
}

#[test]
fn matching_the_base_graph() {
    // The data blocks and what is inferred are not part of the base graph.
    let rule_set = "DATA { :b :p 1 }
         RULE { ?s :everywhere 1 } WHERE { ?s :p 1 }
         RULE { ?s :given 1 } WHERE GROUND { ?s :p 1 }
         RULE { ?s :added 1 } WHERE { ?s :p 1 NOT GROUND { ?s :p 1 } }";
    assert_eq!(
        inferred(rule_set, ":a :p 1 ."),
        lines(":b :p 1 ; :everywhere 1 ; :added 1 . :a :everywhere 1 ; :given 1 .")
    );
    // WHERE GROUND also holds for the patterns inside NOT and GROUP.
    assert_eq!(
        inferred(
            "RULE { :a :q 1 } WHERE { }
             RULE { ?s :plain 1 } WHERE GROUND { ?s :p 1 NOT { ?s :q 1 } }
             RULE { ?s :n ?n } WHERE GROUND { GROUP BY ?s { ?s ?p 1 } [ ?n := COUNT(*) ] }",
            ":a :p 1 ."
        ),
        lines(":a :q 1 ; :plain 1 ; :n 1 .")
    );
}

#[test]
fn the_limits() {
    let chain: String = (0..40)
        .map(|i| format!(":n{i} :next :n{} .\n", i + 1))
        .collect();
    let closure = rules(
        "RULE { ?x :reaches ?y } WHERE { ?x :next ?y }
         RULE { ?x :reaches ?z } WHERE { ?x :next ?y . ?y :reaches ?z }",
    );
    // Rules that are evaluated repeatedly end by themselves, so the limit
    // on iterations is not for them.
    let options = Options {
        max_rule_iterations: 3,
        ..Options::default()
    };
    assert_eq!(
        infer(&graph(&chain), &closure, &options).unwrap().len(),
        40 * 41 / 2
    );

    let options = Options {
        max_inferred_triples: 100,
        ..Options::default()
    };
    let failure = infer(&graph(&chain), &closure, &options).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::ResourceLimit);
    // A data block counts too.
    let options = Options {
        max_inferred_triples: 1,
        ..Options::default()
    };
    let failure = infer(&Graph::new(), &rules("DATA { :a :p 1 , 2 }"), &options).unwrap_err();
    assert_eq!(failure.kind(), FailureKind::ResourceLimit);
}

#[test]
fn the_same_rule_set_serves_many_graphs() {
    let rule_set = rules("RULE { [] :saw ?s } WHERE { ?s :p 1 }");
    let copy = rule_set.clone();
    let first = infer(&graph(":a :p 1 ."), &rule_set, &Options::default()).unwrap();
    let second = infer(&graph(":a :p 1 ."), &copy, &Options::default()).unwrap();
    assert_eq!((first.len(), second.len()), (1, 1));
    // The blank nodes of two evaluations are different nodes.
    assert_ne!(first.triples().next(), second.triples().next());
}
