//! Runs the W3C SHACL 1.2 test suite against `shacl-rs`.
//!
//! The suite is the `w3c/data-shapes` repository, vendored as a git submodule
//! under `vendor/data-shapes`. Nothing here touches the network.

pub mod compare;
pub mod manifest;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use shacl_rs::rdf::{Term, is_iri};
use shacl_rs::ui::Entry;
use shacl_rs::vocab::sh;
use shacl_rs::{FailureKind, NamedNode, Options, Shapes};

use manifest::{BASE, Loader, TestCase, mf, sht};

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
    let mut loader = Loader::new(suite_root());
    let tests = loader.tests(&format!("{BASE}manifest.ttl"))?;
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
        .is_some_and(|value| shacl_rs::literal::is_true(&value));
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
        shacl_rs::evaluate(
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
) -> Result<shacl_rs::Graph, String> {
    match test.graph.object(action, predicate) {
        Some(Term::NamedNode(iri)) if iri.as_str() == test.file_iri => Ok(test.graph.clone()),
        Some(Term::NamedNode(iri)) => loader.graph(iri.as_str()),
        _ => Err(format!("the action has no <{predicate}>")),
    }
}

/// Reads the expected entries of a presentation order: a list of property
/// shapes and of group entries, which are nodes with `sht:group` and the
/// list `sht:members`.
fn expected_entries(graph: &shacl_rs::Graph, list: &Term) -> Result<Vec<Entry>, String> {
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
                .map(|node_shape| shacl_rs::ui::presentation_order(&shapes, &node_shape)),
            sht::ROLE_PRECEDENCE => selector(sht::NODE_SHAPE).and_then(|node_shape| {
                let role = selector(sht::PROPERTY_ROLE)?;
                Ok(properties(shacl_rs::ui::role_precedence(
                    &shapes,
                    &node_shape,
                    &role,
                )))
            }),
            sht::TABLE_COLUMN_ORDER => selector(sht::PROPERTY_SHAPE).map(|property_shape| {
                properties(shacl_rs::ui::table_columns(&shapes, &property_shape))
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
    let expected: Vec<shacl_rs::Triple> = if expects_failure {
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

    let inferred = shacl_rs::infer(&data, &Shapes::compile(&shapes), &Options::default(), &[]);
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
            let actual: Vec<shacl_rs::Triple> = inferred.triples().collect();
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

    let result = shacl_rs::validate(&data, &Shapes::compile(&shapes), &options);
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
                    shacl_rs::vocab::rdf::TYPE,
                    &shacl_rs::rdf::named(sh::VALIDATION_REPORT).into(),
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

/// The same table as Markdown, for `CONFORMANCE.md`.
pub fn conformance_markdown(runs: &[TestRun], suite_commit: &str) -> String {
    let (by_folder, total) = tally(runs);
    let mut out = String::new();
    out.push_str("# Conformance\n\n");
    out.push_str("Results of the W3C SHACL 1.2 test suite, generated by\n");
    out.push_str("`cargo run -p shacl-rs-testsuite -- --conformance CONFORMANCE.md`.\n\n");
    let _ = writeln!(
        out,
        "- Test suite: `w3c/data-shapes` at commit `{suite_commit}`"
    );
    out.push_str("- Specification: SHACL 1.2 Working Drafts (Core dated 2026-11-26)\n\n");
    out.push_str("\"Unsupported\" counts tests whose type has no handler yet, or whose shapes\n");
    out.push_str("graph uses a feature the engine reports as not implemented.\n\n");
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
    let failing: Vec<&TestRun> = runs
        .iter()
        .filter(|r| matches!(r.outcome, Outcome::Fail(_)))
        .collect();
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
    if !failing.is_empty() {
        out.push_str("\n## Failing tests\n\n");
        for run in failing {
            let reason = run
                .ignored
                .as_ref()
                .map(|i| format!(": {}", i.reason))
                .unwrap_or_default();
            let _ = writeln!(out, "- `{}`{reason}", run.test.id);
        }
    }
    out
}

/// An EARL report in the form the W3C implementation-report page reads.
pub fn earl(runs: &[TestRun]) -> String {
    const SUBJECT: &str = "https://crates.io/crates/shacl-rs";
    let mut out = String::new();
    out.push_str("@prefix doap: <http://usefulinc.com/ns/doap#> .\n");
    out.push_str("@prefix earl: <http://www.w3.org/ns/earl#> .\n\n");
    let _ = writeln!(
        out,
        "<{SUBJECT}> a doap:Project, earl:Software, earl:TestSubject ;\n  doap:name \"shacl-rs {}\" ;\n  doap:programming-language \"Rust\" .\n",
        env!("CARGO_PKG_VERSION")
    );
    for run in runs {
        let outcome = match run.outcome {
            Outcome::Pass => "earl:passed",
            Outcome::Fail(_) => "earl:failed",
            Outcome::Unsupported(_) => "earl:untested",
        };
        let _ = writeln!(
            out,
            "[ a earl:Assertion ;\n  earl:assertedBy <{SUBJECT}> ;\n  earl:subject <{SUBJECT}> ;\n  earl:test <urn:x-shacl-test:/{}> ;\n  earl:result [ a earl:TestResult ; earl:mode earl:automatic ; earl:outcome {outcome} ] ] .",
            run.test.id
        );
    }
    out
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
    use shacl_rs::report::string_to_json as quote;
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
        let native = match shacl_rs::validate(&data, &Shapes::compile(&shapes), &options) {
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
