//! Comparing an expected validation report with an actual one, following the
//! W3C SHACL test harness rules.
//!
//! Both reports are reduced to the properties the harness treats as
//! significant, then compared by graph isomorphism. Blank nodes that belong to
//! the data or shapes graph (focus nodes, values, source shapes) are turned
//! into IRIs first, so they must be the very same node on both sides and
//! cannot be matched against each other.

use std::collections::{HashMap, HashSet};

use oxrdf::dataset::CanonicalizationAlgorithm;
use shacl_rs::Path;
use shacl_rs::rdf::{BlankNode, Graph, NamedNode, NamedOrBlankNode, Term, Triple, named};
use shacl_rs::vocab::{rdf, sh, xsd};

/// Result properties that take part in the comparison, besides
/// `sh:resultPath`, `sh:sourceConstraint` and `sh:resultMessage`, which get
/// special treatment.
const RESULT_PROPERTIES: [&str; 5] = [
    sh::FOCUS_NODE,
    sh::RESULT_SEVERITY,
    sh::SOURCE_CONSTRAINT_COMPONENT,
    sh::SOURCE_SHAPE,
    sh::VALUE,
];

/// A report reduced to its significant triples.
pub struct Normalized {
    triples: Vec<Triple>,
    /// One line per result, for explaining a mismatch.
    records: Vec<String>,
    conforms: String,
}

/// Messages (as terms) that appear in the report rooted at `report`.
pub fn messages(graph: &Graph, report: &Term) -> HashSet<Term> {
    graph
        .objects(report, sh::RESULT)
        .iter()
        .flat_map(|r| graph.objects(r, sh::RESULT_MESSAGE))
        .collect()
}

/// Reduces the report rooted at `report` in `graph`.
///
/// `keep_messages` lists the `sh:resultMessage` values to keep; all other
/// messages are dropped. Pass the expected report's own messages for both
/// sides, since messages only count where the test states them.
pub fn normalize(graph: &Graph, report: &Term, keep_messages: &HashSet<Term>) -> Normalized {
    let mut counter = 0usize;
    let mut fresh = || {
        counter += 1;
        BlankNode::new_unchecked(format!("n{counter}"))
    };
    let mut triples = Vec::new();
    let mut records = Vec::new();

    let report_node = fresh();
    triples.push(Triple::new(
        report_node.clone(),
        named(rdf::TYPE),
        named(sh::VALIDATION_REPORT),
    ));
    let conforms = graph.objects(report, sh::CONFORMS);
    for value in &conforms {
        triples.push(Triple::new(
            report_node.clone(),
            named(sh::CONFORMS),
            skolem(value),
        ));
    }
    for value in graph.objects(report, sh::CONFORMANCE_DISALLOWS) {
        triples.push(Triple::new(
            report_node.clone(),
            named(sh::CONFORMANCE_DISALLOWS),
            skolem(&value),
        ));
    }

    for result in graph.objects(report, sh::RESULT) {
        let node = fresh();
        let mut fields = Vec::new();
        triples.push(Triple::new(
            report_node.clone(),
            named(sh::RESULT),
            node.clone(),
        ));
        triples.push(Triple::new(
            node.clone(),
            named(rdf::TYPE),
            named(sh::VALIDATION_RESULT),
        ));
        for property in RESULT_PROPERTIES {
            for value in graph.objects(&result, property) {
                fields.push(format!("{}={value}", local(property)));
                triples.push(Triple::new(node.clone(), named(property), skolem(&value)));
            }
        }
        for value in graph.objects(&result, sh::RESULT_MESSAGE) {
            if keep_messages.contains(&value) {
                fields.push(format!("resultMessage={value}"));
                triples.push(Triple::new(node.clone(), named(sh::RESULT_MESSAGE), value));
            }
        }
        for value in graph.objects(&result, sh::SOURCE_CONSTRAINT) {
            // A blank node here is a deep copy of the constraint: the copies
            // on the two sides are different nodes with the same structure.
            // Without a description to copy, it is a node of the shapes
            // graph and has to be that very node.
            fields.push(format!("sourceConstraint={value}"));
            let copy = if value.is_blank_node() && !graph.outgoing(&value).is_empty() {
                let mut copies = HashMap::new();
                copy_path(graph, &value, &mut copies, &mut fresh, &mut triples)
            } else {
                skolem(&value)
            };
            triples.push(Triple::new(
                node.clone(),
                named(sh::SOURCE_CONSTRAINT),
                copy,
            ));
        }
        for value in graph.objects(&result, sh::RESULT_PATH) {
            // Each result gets its own copy of the path structure, so shared
            // path nodes in either graph do not affect the comparison.
            let mut copies = HashMap::new();
            let copy = copy_path(graph, &value, &mut copies, &mut fresh, &mut triples);
            let shown = Path::parse(graph, &value)
                .map(|p| p.to_string())
                .unwrap_or_else(|_| value.to_string());
            fields.push(format!("resultPath={shown}"));
            triples.push(Triple::new(node.clone(), named(sh::RESULT_PATH), copy));
        }
        fields.sort();
        records.push(fields.join("  "));
    }
    records.sort();
    let conforms = conforms
        .iter()
        .map(|t| t.to_string())
        .collect::<Vec<_>>()
        .join(",");
    Normalized {
        triples,
        records,
        conforms,
    }
}

/// Copies the blank-node structure of a path or a constraint, giving each
/// blank node a fresh one.
fn copy_path(
    graph: &Graph,
    node: &Term,
    copies: &mut HashMap<Term, BlankNode>,
    fresh: &mut dyn FnMut() -> BlankNode,
    out: &mut Vec<Triple>,
) -> Term {
    if !node.is_blank_node() {
        return skolem(node);
    }
    if let Some(copy) = copies.get(node) {
        return Term::BlankNode(copy.clone());
    }
    let copy = fresh();
    copies.insert(node.clone(), copy.clone());
    for (predicate, object) in graph.outgoing(node) {
        let object = copy_path(graph, &object, copies, fresh, out);
        out.push(Triple::new(copy.clone(), predicate, object));
    }
    Term::BlankNode(copy)
}

/// Replaces blank nodes that come from the data or shapes graph by IRIs.
fn skolem(term: &Term) -> Term {
    match term {
        Term::BlankNode(b) => Term::NamedNode(skolem_iri(b)),
        Term::Triple(t) => {
            let subject = match &t.subject {
                NamedOrBlankNode::BlankNode(b) => NamedOrBlankNode::NamedNode(skolem_iri(b)),
                other => other.clone(),
            };
            Term::Triple(Box::new(Triple::new(
                subject,
                t.predicate.clone(),
                skolem(&t.object),
            )))
        }
        other => other.clone(),
    }
}

fn skolem_iri(b: &BlankNode) -> NamedNode {
    NamedNode::new_unchecked(format!("urn:shacl-rs:skolem:{}", b.as_str()))
}

fn local(iri: &str) -> &str {
    iri.rsplit('#').next().unwrap_or(iri)
}

fn canonical(triples: &[Triple]) -> oxrdf::Graph {
    let mut graph: oxrdf::Graph = triples.iter().collect();
    graph.canonicalize(CanonicalizationAlgorithm::Unstable);
    graph
}

/// Compares two normalised reports; `Err` explains the difference.
pub fn compare(expected: &Normalized, actual: &Normalized) -> Result<(), String> {
    if canonical(&expected.triples) == canonical(&actual.triples) {
        return Ok(());
    }
    let mut out = String::from("validation report differs from the expected one\n");
    if expected.conforms != actual.conforms {
        out.push_str(&format!(
            "  sh:conforms: expected {}, got {}\n",
            expected.conforms, actual.conforms
        ));
    }
    let (missing, unexpected) = multiset_diff(&expected.records, &actual.records);
    for record in &missing {
        out.push_str(&format!("  missing:    {record}\n"));
    }
    for record in &unexpected {
        out.push_str(&format!("  unexpected: {record}\n"));
    }
    if missing.is_empty() && unexpected.is_empty() && expected.conforms == actual.conforms {
        out.push_str(
            "  the results match field by field; the graphs differ in blank-node structure\n",
        );
    }
    Err(out)
}

fn multiset_diff(expected: &[String], actual: &[String]) -> (Vec<String>, Vec<String>) {
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for record in expected {
        *counts.entry(record).or_default() += 1;
    }
    for record in actual {
        *counts.entry(record).or_default() -= 1;
    }
    let mut missing = Vec::new();
    let mut unexpected = Vec::new();
    for (record, count) in counts {
        for _ in 0..count.max(0) {
            missing.push(record.to_owned());
        }
        for _ in 0..(-count).max(0) {
            unexpected.push(record.to_owned());
        }
    }
    missing.sort();
    unexpected.sort();
    (missing, unexpected)
}

/// The triple whose subject, predicate and object are the three members of
/// a list, if they can be the parts of a triple.
pub fn triple_of(parts: &[Term]) -> Option<Triple> {
    let [subject, Term::NamedNode(predicate), object] = parts else {
        return None;
    };
    let subject = match subject {
        Term::NamedNode(iri) => NamedOrBlankNode::NamedNode(iri.clone()),
        Term::BlankNode(node) => NamedOrBlankNode::BlankNode(node.clone()),
        _ => return None,
    };
    Some(Triple::new(subject, predicate.clone(), object.clone()))
}

/// Compares the triples that rules inferred with the expected ones, as
/// graphs: the same triples up to the names of blank nodes, with nothing
/// missing and nothing extra. `Err` lists the triples without blank nodes
/// that only one side has.
pub fn compare_triples(expected: &[Triple], actual: &[Triple]) -> Result<(), String> {
    if canonical(expected) == canonical(actual) {
        return Ok(());
    }
    let ground = |triples: &[Triple]| -> HashSet<String> {
        triples
            .iter()
            .map(Triple::to_string)
            .filter(|triple| !triple.contains("_:"))
            .collect()
    };
    let (expected_ground, actual_ground) = (ground(expected), ground(actual));
    let mut missing: Vec<&String> = expected_ground.difference(&actual_ground).collect();
    let mut unexpected: Vec<&String> = actual_ground.difference(&expected_ground).collect();
    missing.sort();
    unexpected.sort();
    let mut out = format!(
        "the inferred triples differ from the expected ones: expected {}, got {}\n",
        expected.iter().collect::<HashSet<_>>().len(),
        actual.iter().collect::<HashSet<_>>().len()
    );
    for triple in missing {
        out.push_str(&format!("  missing:    {triple}\n"));
    }
    for triple in unexpected {
        out.push_str(&format!("  unexpected: {triple}\n"));
    }
    if expected_ground == actual_ground {
        out.push_str("  the triples without blank nodes match; the others differ\n");
    }
    Err(out)
}

/// True if two terms are the same node for a node expression test: the same
/// RDF term or, unless `strict`, two `xsd:decimal` literals with the same
/// value.
///
/// The second case is there because the suite writes some expected decimals
/// in a lexical form that SPARQL does not prescribe, such as `4.0` for what
/// `ceil(3.2)` returns: a result of `"4"^^xsd:decimal` is that same number.
pub fn same_node(expected: &Term, actual: &Term, strict: bool) -> bool {
    if expected == actual {
        return true;
    }
    let (Term::Literal(e), Term::Literal(a)) = (expected, actual) else {
        return false;
    };
    !strict
        && e.datatype().as_str() == xsd::DECIMAL
        && a.datatype().as_str() == xsd::DECIMAL
        && shacl_rs::literal::compare(expected, actual) == Some(std::cmp::Ordering::Equal)
}

/// Compares the output nodes of a node expression with the expected list:
/// the same nodes with the same number of occurrences, and in the same
/// order unless `ignore_order` is set.
pub fn same_nodes(expected: &[Term], actual: &[Term], ignore_order: bool, strict: bool) -> bool {
    if expected.len() != actual.len() {
        return false;
    }
    if !ignore_order {
        return expected
            .iter()
            .zip(actual)
            .all(|(e, a)| same_node(e, a, strict));
    }
    let mut unmatched: Vec<&Term> = actual.iter().collect();
    expected.iter().all(
        |e| match unmatched.iter().position(|a| same_node(e, a, strict)) {
            Some(position) => {
                unmatched.swap_remove(position);
                true
            }
            None => false,
        },
    )
}

/// Checks the comparison machinery on one expected report: the report must be
/// isomorphic to a copy of itself whose blank nodes have been renamed.
pub fn self_check(graph: &Graph, report: &Term) -> Result<(), String> {
    let keep = messages(graph, report);
    let original = normalize(graph, report, &keep);
    let renamed: Vec<Triple> = original
        .triples
        .iter()
        .rev()
        .map(|t| {
            Triple::new(
                rename_subject(&t.subject),
                t.predicate.clone(),
                rename(&t.object),
            )
        })
        .collect();
    if canonical(&original.triples) == canonical(&renamed) {
        Ok(())
    } else {
        Err("expected report is not isomorphic to a renamed copy of itself".to_owned())
    }
}

fn rename_subject(subject: &NamedOrBlankNode) -> NamedOrBlankNode {
    match subject {
        NamedOrBlankNode::BlankNode(b) => {
            NamedOrBlankNode::BlankNode(BlankNode::new_unchecked(format!("x{}", b.as_str())))
        }
        other => other.clone(),
    }
}

fn rename(term: &Term) -> Term {
    match term {
        Term::BlankNode(b) => Term::BlankNode(BlankNode::new_unchecked(format!("x{}", b.as_str()))),
        Term::Triple(t) => Term::Triple(Box::new(Triple::new(
            rename_subject(&t.subject),
            t.predicate.clone(),
            rename(&t.object),
        ))),
        other => other.clone(),
    }
}
