//! Runs the W3C SHACL 1.2 test suite against `shacler`.
//!
//! The suite is the `w3c/data-shapes` repository, cloned (untracked) into
//! `vendor/data-shapes`. Nothing here touches the network.

pub mod compare;
pub mod manifest;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use shacler::rdf::{Term, is_iri};
use shacler::srl::RuleSet;
use shacler::ui::Entry;
use shacler::vocab::sh;
use shacler::{FailureKind, NamedNode, Options, Shapes};

use manifest::{BASE, Loader, SRL_MANIFEST, TestCase, mf, sht, srlt};

/// What happened when a test ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The engine produced the expected result.
    Pass,
    /// The engine produced a different result.
    Fail(String),
    /// The test needs something that is not implemented: a test type without
    /// a handler, or a shapes-graph feature the engine reports as unsupported.
    Unsupported(String),
}

/// A test together with its outcome.
#[derive(Clone, Debug)]
pub struct TestRun {
    pub test: TestCase,
    pub outcome: Outcome,
    /// The reason from `ignored.toml`, if the test is listed there.
    pub ignored: Option<Ignore>,
    /// True for a node expression test that passes although the engine's
    /// output is not term-equal to the expected nodes: an `xsd:decimal` is
    /// written in another lexical form. See [`compare::same_node`].
    pub by_value: bool,
}

/// An entry of `ignored.toml` that applies to a test.
#[derive(Clone, Debug)]
pub struct Ignore {
    pub reason: String,
    /// True if the entry names this test exactly, false if it names a folder.
    pub exact: bool,
}

/// The `tests` folder of the vendored suite.
pub fn suite_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/data-shapes/shacl12-test-suite/tests")
}

/// The list of tests that are expected not to pass, with reasons.
///
/// Each line is `"<test id>" = "<reason>"`; an id ending in `/` covers a
/// whole folder.
pub fn ignore_list() -> Vec<(String, String)> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ignored.toml");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            Some((
                key.trim().trim_matches('"').to_owned(),
                value.trim().trim_matches('"').to_owned(),
            ))
        })
        .collect()
}

fn ignore_for(id: &str, list: &[(String, String)]) -> Option<Ignore> {
    if let Some((_, reason)) = list.iter().find(|(key, _)| key == id) {
        return Some(Ignore {
            reason: reason.clone(),
            exact: true,
        });
    }
    list.iter()
        .filter(|(key, _)| key.ends_with('/') && id.starts_with(key.as_str()))
        .max_by_key(|(key, _)| key.len())
        .map(|(_, reason)| Ignore {
            reason: reason.clone(),
            exact: false,
        })
}

/// Loads and runs every test of the main manifest.
pub fn run_suite() -> Result<Vec<TestRun>, String> {
    run_manifest(&format!("{BASE}manifest.ttl"))
}

/// Loads and runs every SPARQL-RL test. They have a root manifest of their
/// own, which the main manifest does not include.
pub fn run_srl_suite() -> Result<Vec<TestRun>, String> {
    run_manifest(SRL_MANIFEST)
}

fn run_manifest(manifest_iri: &str) -> Result<Vec<TestRun>, String> {
    let mut loader = Loader::new(suite_root());
    let tests = loader.tests(manifest_iri)?;
    let ignores = ignore_list();
    Ok(tests
        .into_iter()
        .map(|test| {
            let outcome = run_test(&mut loader, &test);
            let ignored = ignore_for(&test.id, &ignores);
            let by_value = outcome == Outcome::Pass
                && test.kind == sht::EVAL_NODE_EXPR
                && run_eval_node_expr(&test, true) != Outcome::Pass;
            TestRun {
                test,
                outcome,
                ignored,
                by_value,
            }
        })
        .collect())
}

/// Runs one test.
pub fn run_test(loader: &mut Loader, test: &TestCase) -> Outcome {
    let run = || match test.kind.as_str() {
        sht::VALIDATE => run_validate(loader, test),
        sht::EVAL_NODE_EXPR => run_eval_node_expr(test, false),
        sht::INFER => run_infer(loader, test),
        sht::EVAL_ORDER => run_eval_order(loader, test),
        srlt::POSITIVE_SYNTAX => run_srl_check(loader, test, Stage::Syntax, true),
        srlt::NEGATIVE_SYNTAX => run_srl_check(loader, test, Stage::Syntax, false),
        srlt::POSITIVE_WELL_FORMEDNESS => run_srl_check(loader, test, Stage::WellFormedness, true),
        srlt::NEGATIVE_WELL_FORMEDNESS => run_srl_check(loader, test, Stage::WellFormedness, false),
        srlt::POSITIVE_STRATIFICATION => run_srl_check(loader, test, Stage::Stratification, true),
        srlt::NEGATIVE_STRATIFICATION => run_srl_check(loader, test, Stage::Stratification, false),
        srlt::EVAL => run_srl_eval(loader, test),
        other => Outcome::Unsupported(format!(
            "no handler for test type {}",
            other.rsplit('#').next().unwrap_or(other)
        )),
    };
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(outcome) => outcome,
        Err(panic) => {
            let message = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("unknown panic");
            Outcome::Fail(format!("the engine panicked: {message}"))
        }
    }
}

/// What a SPARQL-RL test of a rule set checks. The stages are in the order
/// in which a rule set is prepared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Syntax,
    WellFormedness,
    Stratification,
}

/// The stage at which the engine rejects a rule set, if it is one the tests
/// know.
fn rejected_at(error: &shacler::srl::Error) -> Option<Stage> {
    use shacler::srl::ErrorKind;
    match error.kind() {
        ErrorKind::Syntax => Some(Stage::Syntax),
        ErrorKind::NotWellFormed => Some(Stage::WellFormedness),
        ErrorKind::NotStratified => Some(Stage::Stratification),
        ErrorKind::Imports => None,
    }
}

/// The rule set at `iri`, parsed with `iri` as its base.
fn rule_set(loader: &Loader, iri: &str) -> Result<Result<RuleSet, shacler::srl::Error>, String> {
    Ok(RuleSet::parse(&loader.text(iri)?, Some(iri)))
}

/// Runs a SPARQL-RL syntax, well-formedness or stratification test: the
/// rule set at `mf:action` has to pass the stage (a positive test) or be
/// rejected at exactly that stage (a negative one).
///
/// A positive test says nothing about the later stages, so a rule set that
/// the engine rejects later still passes it. One that is rejected earlier
/// than the stage under test fails: the tests of a stage are all meant to
/// get that far.
fn run_srl_check(loader: &Loader, test: &TestCase, stage: Stage, positive: bool) -> Outcome {
    let Some(Term::NamedNode(action)) = test.graph.object(&test.node, mf::ACTION) else {
        return Outcome::Fail("mf:action is not the IRI of a rule set".to_owned());
    };
    let parsed = match rule_set(loader, action.as_str()) {
        Ok(parsed) => parsed,
        Err(e) => return Outcome::Fail(e),
    };
    let name = test.name.as_deref().unwrap_or_default();
    let error = match parsed {
        Ok(_) if positive => return Outcome::Pass,
        Ok(_) => {
            return Outcome::Fail(format!(
                "{name}: the rule set was accepted, but the test expects it to be rejected"
            ));
        }
        Err(error) => error,
    };
    match (rejected_at(&error), positive) {
        (None, _) => Outcome::Unsupported(format!("{name}: {error}")),
        (Some(at), true) if at > stage => Outcome::Pass,
        (Some(at), false) if at == stage => Outcome::Pass,
        _ => Outcome::Fail(format!("{name}: {error}")),
    }
}

/// Runs a SPARQL-RL evaluation test: the rule set at `srlt:ruleset` is
/// evaluated on the graph at `srlt:data`, and the inference graph has to be
/// isomorphic to the graph at `mf:result`.
fn run_srl_eval(loader: &mut Loader, test: &TestCase) -> Outcome {
    let graph = &test.graph;
    let Some(action) = graph.object(&test.node, mf::ACTION) else {
        return Outcome::Fail("the test has no mf:action".to_owned());
    };
    let iri_of = |subject: &Term, predicate: &str| match graph.object(subject, predicate) {
        Some(Term::NamedNode(iri)) => Ok(iri.into_string()),
        _ => Err(format!("<{predicate}> is not the IRI of a file")),
    };
    let files = iri_of(&action, srlt::RULESET).and_then(|rules| {
        Ok((
            rules,
            iri_of(&action, srlt::DATA)?,
            iri_of(&test.node, mf::RESULT)?,
        ))
    });
    let (rules, data, result) = match files {
        Ok(files) => files,
        Err(e) => return Outcome::Fail(e),
    };
    let rules = match rule_set(loader, &rules) {
        Ok(Ok(rules)) => rules,
        Ok(Err(error)) if rejected_at(&error).is_none() => {
            return Outcome::Unsupported(error.to_string());
        }
        Ok(Err(error)) => return Outcome::Fail(error.to_string()),
        Err(e) => return Outcome::Fail(e),
    };
    let (data, expected) = match loader.graph(&data).and_then(|data| {
        let expected = loader.graph(&result)?;
        Ok((data, expected))
    }) {
        Ok(graphs) => graphs,
        Err(e) => return Outcome::Fail(e),
    };
    match shacler::srl::infer(&data, &rules, &Options::default()) {
        Err(failure) if failure.kind() == FailureKind::Unsupported => {
            Outcome::Unsupported(failure.to_string())
        }
        Err(failure) => Outcome::Fail(format!("the engine reported a failure: {failure}")),
        Ok(inferred) => {
            let expected: Vec<shacler::Triple> = expected.triples().collect();
            let actual: Vec<shacler::Triple> = inferred.triples().collect();
            match compare::compare_triples(&expected, &actual) {
                Ok(()) => Outcome::Pass,
                Err(diff) => Outcome::Fail(diff),
            }
        }
    }
}

/// Runs a node expression test: the expression at `sht:nodeExpr` is
/// evaluated with the test file as both the focus graph and the shapes
/// graph, and its output nodes are compared with the list at `mf:result`.
///
/// With `strict`, only the same RDF terms count as the same nodes.
fn run_eval_node_expr(test: &TestCase, strict: bool) -> Outcome {
    let graph = &test.graph;
    let Some(action) = graph.object(&test.node, mf::ACTION) else {
        return Outcome::Fail("the test has no mf:action".to_owned());
    };
    let Some(expected) = graph.object(&test.node, mf::RESULT) else {
        return Outcome::Fail("the test has no mf:result".to_owned());
    };
    let Some(node) = graph.object(&action, sht::NODE_EXPR) else {
        return Outcome::Fail("the action has no sht:nodeExpr".to_owned());
    };
    let focus = graph.object(&action, sht::FOCUS_NODE);
    let ignore_order = graph
        .object(&action, sht::IGNORE_ORDER)
        .is_some_and(|value| shacler::literal::is_true(&value));
    let mut scope: Vec<(String, Term)> = graph
        .outgoing(&action)
        .into_iter()
        .filter_map(|(predicate, value)| {
            let name = predicate.as_str().strip_prefix(sht::SCOPE)?;
            Some((name.to_owned(), value))
        })
        .collect();
    scope.sort_by(|a, b| a.0.cmp(&b.0));
    let expects_failure = is_iri(&expected, sht::FAILURE);
    let expected_nodes = match graph.list(&expected) {
        Some(nodes) if !expects_failure => nodes,
        None if !expects_failure => {
            return Outcome::Fail(
                "mf:result is neither a list of nodes nor sht:Failure".to_owned(),
            );
        }
        _ => Vec::new(),
    };

    let shapes = Shapes::compile(graph);
    let result = shapes.expression(&node).and_then(|expression| {
        shacler::evaluate(
            graph,
            &expression,
            &Options::default(),
            focus.as_ref(),
            &scope,
        )
    });
    let show = |nodes: &[Term]| {
        let nodes: Vec<String> = nodes.iter().map(Term::to_string).collect();
        format!("( {} )", nodes.join(" "))
    };
    match result {
        Err(failure) if failure.kind() == FailureKind::Unsupported => {
            Outcome::Unsupported(failure.to_string())
        }
        Err(_) if expects_failure => Outcome::Pass,
        Err(failure) => Outcome::Fail(format!("the engine reported a failure: {failure}")),
        Ok(actual) if expects_failure => Outcome::Fail(format!(
            "expected a failure, but the expression produced {}",
            show(&actual)
        )),
        Ok(actual) => {
            if compare::same_nodes(&expected_nodes, &actual, ignore_order, strict) {
                Outcome::Pass
            } else {
                Outcome::Fail(format!(
                    "expected {}{}, got {}",
                    show(&expected_nodes),
                    if ignore_order { " in any order" } else { "" },
                    show(&actual)
                ))
            }
        }
    }
}

/// Loads the graph an action names with `predicate`: the test file itself,
/// or another file of the suite.
fn action_graph(
    loader: &mut Loader,
    test: &TestCase,
    action: &Term,
    predicate: &str,
) -> Result<shacler::Graph, String> {
    match test.graph.object(action, predicate) {
        Some(Term::NamedNode(iri)) if iri.as_str() == test.file_iri => Ok(test.graph.clone()),
        Some(Term::NamedNode(iri)) => loader.graph(iri.as_str()),
        _ => Err(format!("the action has no <{predicate}>")),
    }
}

/// Reads the expected entries of a presentation order: a list of property
/// shapes and of group entries, which are nodes with `sht:group` and the
/// list `sht:members`.
fn expected_entries(graph: &shacler::Graph, list: &Term) -> Result<Vec<Entry>, String> {
    let members = graph
        .list(list)
        .ok_or_else(|| format!("{list} is not a list"))?;
    members
        .into_iter()
        .map(|member| {
            let groups = graph.objects(&member, sht::GROUP);
            let lists = graph.objects(&member, sht::MEMBERS);
            match (groups.as_slice(), lists.as_slice()) {
                ([], []) => Ok(Entry::Property(member)),
                ([group], [list]) => Ok(Entry::Group {
                    group: group.clone(),
                    members: expected_entries(graph, list)?,
                }),
                _ => Err(format!(
                    "the group entry {member} needs one sht:group and one sht:members"
                )),
            }
        })
        .collect()
}

fn show_entries(entries: &[Entry]) -> String {
    let parts: Vec<String> = entries
        .iter()
        .map(|entry| match entry {
            Entry::Property(property) => property.to_string(),
            Entry::Group { group, members } => {
                format!("[ {group} {} ]", show_entries(members))
            }
        })
        .collect();
    format!("( {} )", parts.join(" "))
}

/// Runs a SHACL UI ordering test: the ordering that `sht:orderingContext`
/// names is computed over the shapes graph and compared with the list at
/// `mf:result`, member by member.
fn run_eval_order(loader: &mut Loader, test: &TestCase) -> Outcome {
    let graph = &test.graph;
    let Some(action) = graph.object(&test.node, mf::ACTION) else {
        return Outcome::Fail("the test has no mf:action".to_owned());
    };
    let Some(result) = graph.object(&test.node, mf::RESULT) else {
        return Outcome::Fail("the test has no mf:result".to_owned());
    };
    let shapes = match action_graph(loader, test, &action, sht::SHAPES_GRAPH) {
        Ok(g) => g,
        Err(e) => return Outcome::Fail(e),
    };
    let expected = match expected_entries(graph, &result) {
        Ok(entries) => entries,
        Err(e) => return Outcome::Fail(format!("mf:result: {e}")),
    };
    let selector = |predicate: &str| {
        graph
            .object(&action, predicate)
            .ok_or_else(|| format!("the action has no <{predicate}>"))
    };
    let properties =
        |terms: Vec<Term>| -> Vec<Entry> { terms.into_iter().map(Entry::Property).collect() };
    let context = graph.object(&action, sht::ORDERING_CONTEXT);
    let actual = match context {
        Some(Term::NamedNode(context)) => match context.as_str() {
            sht::PRESENTATION_ORDER => selector(sht::NODE_SHAPE)
                .map(|node_shape| shacler::ui::presentation_order(&shapes, &node_shape)),
            sht::ROLE_SELECTION => selector(sht::NODE_SHAPE).and_then(|node_shape| {
                let role = selector(sht::PROPERTY_ROLE)?;
                Ok(properties(shacler::ui::properties_with_role(
                    &shapes,
                    &node_shape,
                    &role,
                )))
            }),
            sht::TABLE_COLUMN_ORDER => selector(sht::PROPERTY_SHAPE).map(|property_shape| {
                properties(shacler::ui::table_columns(&shapes, &property_shape))
            }),
            other => {
                return Outcome::Unsupported(format!(
                    "no handler for the ordering context <{other}>"
                ));
            }
        },
        _ => return Outcome::Fail("the action has no sht:orderingContext".to_owned()),
    };
    match actual {
        Err(e) => Outcome::Fail(e),
        Ok(actual) if actual == expected => Outcome::Pass,
        Ok(actual) => Outcome::Fail(format!(
            "expected {}, got {}",
            show_entries(&expected),
            show_entries(&actual)
        )),
    }
}

/// Runs an inference test: all rules of the shapes graph are executed on the
/// data graph, and the inferred triples are compared with `mf:result`, which
/// is a list of triples written as three-item lists, the IRI of a file with
/// the triples, or `sht:Failure`.
///
/// The inferred triples are the ones the data graph does not have. They are
/// compared with the expected ones as graphs, so the blank nodes the rules
/// create match the blank nodes of `mf:result` by their place in the graph.
fn run_infer(loader: &mut Loader, test: &TestCase) -> Outcome {
    let graph = &test.graph;
    let Some(action) = graph.object(&test.node, mf::ACTION) else {
        return Outcome::Fail("the test has no mf:action".to_owned());
    };
    let Some(result) = graph.object(&test.node, mf::RESULT) else {
        return Outcome::Fail("the test has no mf:result".to_owned());
    };
    let data = match action_graph(loader, test, &action, sht::DATA_GRAPH) {
        Ok(g) => g,
        Err(e) => return Outcome::Fail(e),
    };
    let shapes = match action_graph(loader, test, &action, sht::SHAPES_GRAPH) {
        Ok(g) => g,
        Err(e) => return Outcome::Fail(e),
    };
    let expects_failure = is_iri(&result, sht::FAILURE);
    let expected: Vec<shacler::Triple> = if expects_failure {
        Vec::new()
    } else if let Some(members) = graph.list(&result) {
        let mut triples = Vec::new();
        for member in &members {
            match graph
                .list(member)
                .and_then(|parts| compare::triple_of(&parts))
            {
                Some(triple) => triples.push(triple),
                None => {
                    return Outcome::Fail(format!(
                        "the member {member} of mf:result is not a list of the subject, predicate and object of a triple"
                    ));
                }
            }
        }
        triples
    } else if let Term::NamedNode(iri) = &result {
        match loader.graph(iri.as_str()) {
            Ok(graph) => graph.triples().collect(),
            Err(e) => return Outcome::Fail(e),
        }
    } else {
        return Outcome::Fail(
            "mf:result is neither a list of triples, a graph nor sht:Failure".to_owned(),
        );
    };

    let inferred = shacler::infer(&data, &Shapes::compile(&shapes), &Options::default(), &[]);
    match inferred {
        Err(failure) if failure.kind() == FailureKind::Unsupported => {
            Outcome::Unsupported(failure.to_string())
        }
        Err(_) if expects_failure => Outcome::Pass,
        Err(failure) => Outcome::Fail(format!("the engine reported a failure: {failure}")),
        Ok(inferred) if expects_failure => Outcome::Fail(format!(
            "expected a failure, but the rules inferred {} triples",
            inferred.len()
        )),
        Ok(inferred) => {
            let actual: Vec<shacler::Triple> = inferred.triples().collect();
            match compare::compare_triples(&expected, &actual) {
                Ok(()) => Outcome::Pass,
                Err(diff) => Outcome::Fail(diff),
            }
        }
    }
}

fn run_validate(loader: &mut Loader, test: &TestCase) -> Outcome {
    let graph = &test.graph;
    let Some(action) = graph.object(&test.node, mf::ACTION) else {
        return Outcome::Fail("the test has no mf:action".to_owned());
    };
    let Some(expected) = graph.object(&test.node, mf::RESULT) else {
        return Outcome::Fail("the test has no mf:result".to_owned());
    };
    let data = match action_graph(loader, test, &action, sht::DATA_GRAPH) {
        Ok(g) => g,
        Err(e) => return Outcome::Fail(e),
    };
    let shapes = match action_graph(loader, test, &action, sht::SHAPES_GRAPH) {
        Ok(g) => g,
        Err(e) => return Outcome::Fail(e),
    };

    // The disallowed severities are an input of the validation, stated on the
    // expected report.
    let disallows: Vec<NamedNode> = graph
        .objects(&expected, sh::CONFORMANCE_DISALLOWS)
        .into_iter()
        .filter_map(|t| match t {
            Term::NamedNode(n) => Some(n),
            _ => None,
        })
        .collect();
    let options = Options {
        conformance_disallows: (!disallows.is_empty()).then_some(disallows),
        ..Options::default()
    };

    let result = shacler::validate(&data, &Shapes::compile(&shapes), &options);
    let expects_failure = is_iri(&expected, sht::FAILURE);
    match result {
        Err(failure) if failure.kind() == FailureKind::Unsupported => {
            Outcome::Unsupported(failure.to_string())
        }
        Err(_) if expects_failure => Outcome::Pass,
        Err(failure) => Outcome::Fail(format!("the engine reported a failure: {failure}")),
        Ok(_) if expects_failure => {
            Outcome::Fail("expected a failure, but validation produced a report".to_owned())
        }
        Ok(report) => {
            let actual_graph = report.to_graph();
            let Some(actual_node) = actual_graph
                .subjects(
                    shacler::vocab::rdf::TYPE,
                    &shacler::rdf::named(sh::VALIDATION_REPORT).into(),
                )
                .pop()
            else {
                return Outcome::Fail("the report graph has no sh:ValidationReport".to_owned());
            };
            let keep = compare::messages(graph, &expected);
            let expected = compare::normalize(graph, &expected, &keep);
            let actual = compare::normalize(&actual_graph, &actual_node, &keep);
            match compare::compare(&expected, &actual) {
                Ok(()) => Outcome::Pass,
                Err(diff) => Outcome::Fail(diff),
            }
        }
    }
}

/// Pass counts for one folder of the suite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub unsupported: usize,
}

/// The folder a test is counted under: its path without the test name, at
/// most two levels deep.
pub fn folder(id: &str) -> String {
    let mut parts: Vec<&str> = id.split('/').collect();
    parts.pop();
    parts.truncate(2);
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// Counts per folder, plus the grand total under the key `total`.
pub fn tally(runs: &[TestRun]) -> (BTreeMap<String, Counts>, Counts) {
    let mut by_folder: BTreeMap<String, Counts> = BTreeMap::new();
    let mut total = Counts::default();
    for run in runs {
        for counts in [
            by_folder.entry(folder(&run.test.id)).or_default(),
            &mut total,
        ] {
            counts.total += 1;
            match run.outcome {
                Outcome::Pass => counts.passed += 1,
                Outcome::Fail(_) => counts.failed += 1,
                Outcome::Unsupported(_) => counts.unsupported += 1,
            }
        }
    }
    (by_folder, total)
}

/// A plain-text table of pass counts per folder.
pub fn table(runs: &[TestRun]) -> String {
    let (by_folder, total) = tally(runs);
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<28} {:>6} {:>6} {:>6} {:>11}",
        "folder", "tests", "passed", "failed", "unsupported"
    );
    let mut row = |name: &str, c: &Counts| {
        let _ = writeln!(
            out,
            "{:<28} {:>6} {:>6} {:>6} {:>11}",
            name, c.total, c.passed, c.failed, c.unsupported
        );
    };
    for (name, counts) in &by_folder {
        row(name, counts);
    }
    row("total", &total);
    out
}

/// The table of pass counts per folder as Markdown.
fn markdown_table(runs: &[TestRun], out: &mut String) {
    let (by_folder, total) = tally(runs);
    out.push_str("| Folder | Tests | Passed | Failed | Unsupported |\n");
    out.push_str("|---|---:|---:|---:|---:|\n");
    for (name, c) in &by_folder {
        let _ = writeln!(
            out,
            "| `{name}` | {} | {} | {} | {} |",
            c.total, c.passed, c.failed, c.unsupported
        );
    }
    let _ = writeln!(
        out,
        "| **Total** | **{}** | **{}** | **{}** | **{}** |",
        total.total, total.passed, total.failed, total.unsupported
    );
}

/// The tests that do not pass, as a Markdown list under `heading`.
fn markdown_failing(runs: &[TestRun], heading: &str, out: &mut String) {
    let failing: Vec<&TestRun> = runs
        .iter()
        .filter(|r| matches!(r.outcome, Outcome::Fail(_)))
        .collect();
    if failing.is_empty() {
        return;
    }
    let _ = write!(out, "\n{heading}\n\n");
    for run in failing {
        let reason = run
            .ignored
            .as_ref()
            .map(|i| format!(": {}", i.reason))
            .unwrap_or_default();
        let _ = writeln!(out, "- `{}`{reason}", run.test.id);
    }
}

/// The pass counts as Markdown, for `CONFORMANCE.md`: the tests of the main
/// manifest, then the SPARQL-RL tests.
pub fn conformance_markdown(runs: &[TestRun], srl_runs: &[TestRun], suite_commit: &str) -> String {
    let mut out = String::new();
    out.push_str("# Conformance\n\n");
    out.push_str("Results of the W3C SHACL 1.2 test suite, generated by\n");
    out.push_str("`cargo run -p shacler-testsuite -- --conformance CONFORMANCE.md`.\n\n");
    let _ = writeln!(
        out,
        "- Test suite: `w3c/data-shapes` at commit `{suite_commit}`"
    );
    out.push_str("- Specification: SHACL 1.2 Working Drafts (Core dated 2026-11-26)\n\n");
    out.push_str("\"Unsupported\" counts tests whose type has no handler yet, or whose shapes\n");
    out.push_str("graph uses a feature the engine reports as not implemented.\n\n");
    markdown_table(runs, &mut out);
    let by_value: Vec<&TestRun> = runs.iter().filter(|r| r.by_value).collect();
    if !by_value.is_empty() {
        out.push_str("\n## Passing by value\n\n");
        out.push_str("The output nodes of a node expression are compared with the expected\n");
        out.push_str("nodes as RDF terms, with one exception: two `xsd:decimal` literals with\n");
        out.push_str("the same value are the same node. These tests pass only because of it:\n");
        out.push_str("the suite expects a lexical form such as `4.0` where the engine, like\n");
        out.push_str("XSD 1.1, writes `4`.\n\n");
        for run in by_value {
            let _ = writeln!(out, "- `{}`", run.test.id);
        }
    }
    markdown_failing(runs, "## Failing tests", &mut out);
    out.push_str("\n## SPARQL-RL\n\n");
    out.push_str("The tests of the rules language SPARQL 1.2 RL, which have a root manifest\n");
    out.push_str("of their own (`sparql-rl/manifest-sparql-rl.ttl`) and are named by their\n");
    out.push_str("IRI below `https://w3c.github.io/rdf-tests/`. A syntax, well-formedness\n");
    out.push_str("or stratification test passes if the rule set is accepted, or is\n");
    out.push_str("rejected at exactly that stage; an evaluation test passes if the\n");
    out.push_str("inference graph is isomorphic to the expected graph.\n\n");
    markdown_table(srl_runs, &mut out);
    markdown_failing(srl_runs, "### Failing SPARQL-RL tests", &mut out);
    out
}

/// An EARL report in the form the W3C implementation-report page reads: of
/// the tests of the main manifest, or of the SPARQL-RL tests, which are
/// reported separately. `date` is the time of the run, an `xsd:dateTime`
/// such as [`utc_now`] gives, which every result carries as `dc:date`.
pub fn earl(runs: &[TestRun], date: &str) -> String {
    const SUBJECT: &str = "https://github.com/abaronbo/shacler";
    const DEVELOPER: &str = "https://github.com/abaronbo/";
    const DESCRIPTION: &str = "A SHACL 1.2 engine in Rust, usable as a Rust library, a command-line tool, a WebAssembly package for JavaScript, and a Python package.";
    let mut out = String::new();
    out.push_str("@prefix dc: <http://purl.org/dc/terms/> .\n");
    out.push_str("@prefix doap: <http://usefulinc.com/ns/doap#> .\n");
    out.push_str("@prefix earl: <http://www.w3.org/ns/earl#> .\n");
    out.push_str("@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .\n\n");
    let _ = writeln!(
        out,
        "<{SUBJECT}> a doap:Project, earl:Software, earl:TestSubject ;\n  doap:name \"Shacler {}\" ;\n  doap:description \"{DESCRIPTION}\" ;\n  doap:programming-language \"Rust\" ;\n  doap:repository <{SUBJECT}> ;\n  doap:developer <{DEVELOPER}> .\n",
        env!("CARGO_PKG_VERSION")
    );
    for run in runs {
        let outcome = match run.outcome {
            Outcome::Pass => "earl:passed",
            Outcome::Fail(_) => "earl:failed",
            Outcome::Unsupported(_) => "earl:untested",
        };
        // The SPARQL-RL tests have IRIs that the report page knows them by.
        let test = if run.test.iri.starts_with(manifest::SRL_TESTS) {
            run.test.iri.clone()
        } else {
            format!("urn:x-shacl-test:/{}", run.test.id)
        };
        let _ = writeln!(
            out,
            "[ a earl:Assertion ;\n  earl:assertedBy <{SUBJECT}> ;\n  earl:subject <{SUBJECT}> ;\n  earl:test <{test}> ;\n  earl:result [ a earl:TestResult ; earl:mode earl:automatic ; earl:outcome {outcome} ;\n    dc:date \"{date}\"^^xsd:dateTime ] ] ."
        );
    }
    out
}

/// The current time in UTC as an `xsd:dateTime`, to the second, e.g.
/// `2026-12-02T23:40:00Z`.
pub fn utc_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    utc_date_time(secs)
}

/// Seconds since 1970-01-01T00:00:00Z as an `xsd:dateTime` in UTC.
fn utc_date_time(secs: u64) -> String {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days to a civil date, after Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// The inputs of every `sht:Validate` test together with what the native
/// engine makes of them, as JSON.
///
/// The WebAssembly and Python packages are tested against this: for the same
/// inputs they must give the same report as the engine that the W3C
/// comparison has checked.
///
/// ```json
/// [ { "id": "core/node/and-001",
///     "dataPath": "/abs/path.ttl", "dataBase": "https://...",
///     "shapesPath": "/abs/path.ttl", "shapesBase": "https://...",
///     "conformanceDisallows": null,
///     "w3c": "pass",
///     "native": { "report": { ... } } } ]
/// ```
///
/// `native` is `{"report": ...}` or `{"failure": "<kind code>"}`.
pub fn validate_cases() -> Result<String, String> {
    use shacler::report::string_to_json as quote;
    let mut loader = Loader::new(suite_root());
    let tests = loader.tests(&format!("{BASE}manifest.ttl"))?;
    let mut cases = Vec::new();
    for test in tests.iter().filter(|t| t.kind == sht::VALIDATE) {
        let graph = &test.graph;
        let (Some(action), Some(expected)) = (
            graph.object(&test.node, mf::ACTION),
            graph.object(&test.node, mf::RESULT),
        ) else {
            continue;
        };
        let (Some(Term::NamedNode(data_iri)), Some(Term::NamedNode(shapes_iri))) = (
            graph.object(&action, sht::DATA_GRAPH),
            graph.object(&action, sht::SHAPES_GRAPH),
        ) else {
            continue;
        };
        let disallows: Vec<NamedNode> = graph
            .objects(&expected, sh::CONFORMANCE_DISALLOWS)
            .into_iter()
            .filter_map(|t| match t {
                Term::NamedNode(n) => Some(n),
                _ => None,
            })
            .collect();
        let options = Options {
            conformance_disallows: (!disallows.is_empty()).then_some(disallows.clone()),
            ..Options::default()
        };
        let data = loader.graph(data_iri.as_str())?;
        let shapes = loader.graph(shapes_iri.as_str())?;
        let native = match shacler::validate(&data, &Shapes::compile(&shapes), &options) {
            Ok(report) => format!("{{\"report\":{}}}", report.to_json()),
            Err(failure) => format!("{{\"failure\":{}}}", quote(failure.kind().code())),
        };
        let w3c = match run_test(&mut loader, test) {
            Outcome::Pass => "pass",
            Outcome::Fail(_) => "fail",
            Outcome::Unsupported(_) => "unsupported",
        };
        let path = |iri: &str| -> Result<String, String> {
            let path = loader.local_path(iri)?;
            let path = path
                .canonicalize()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(quote(&path.to_string_lossy()))
        };
        let disallows = if disallows.is_empty() {
            "null".to_owned()
        } else {
            let items: Vec<String> = disallows.iter().map(|d| quote(d.as_str())).collect();
            format!("[{}]", items.join(","))
        };
        cases.push(format!(
            "{{\"id\":{},\"dataPath\":{},\"dataBase\":{},\"shapesPath\":{},\"shapesBase\":{},\"conformanceDisallows\":{disallows},\"w3c\":{},\"native\":{native}}}",
            quote(&test.id),
            path(data_iri.as_str())?,
            quote(data_iri.as_str()),
            path(shapes_iri.as_str())?,
            quote(shapes_iri.as_str()),
            quote(w3c),
        ));
    }
    Ok(format!("[\n{}\n]\n", cases.join(",\n")))
}

#[cfg(test)]
mod tests {
    use super::utc_date_time;

    #[test]
    fn date_times_are_in_utc() {
        assert_eq!(utc_date_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_date_time(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc_date_time(1_798_761_599), "2026-12-31T23:59:59Z");
    }
}
