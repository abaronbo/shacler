//! Validation reports as plain data, with RDF as a serialisation step.

use crate::io;
use crate::path::Path;
use crate::rdf::{BlankNode, Graph, Literal, NamedNode, Term, Triple, named};
use crate::vocab::{rdf, sh, xsd};

/// The outcome of validating a data graph against a shapes graph.
#[derive(Clone, Debug)]
pub struct ValidationReport {
    /// True if no result has a severity in the conformance-disallow set.
    pub conforms: bool,
    /// Every validation result, in the order they were produced.
    pub results: Vec<ValidationResult>,
    /// The conformance-disallow set, if it differs from the default
    /// (`sh:Violation`, `sh:Warning`, `sh:Info`).
    pub conformance_disallows: Option<Vec<NamedNode>>,
}

/// One validation result.
#[derive(Clone, Debug)]
pub struct ValidationResult {
    /// The node that was being validated.
    pub focus_node: Term,
    /// `sh:resultSeverity`
    pub severity: NamedNode,
    /// The constraint component that produced the result.
    pub source_constraint_component: NamedNode,
    /// The shape the focus node was validated against.
    pub source_shape: Term,
    /// The path of the property shape, or the offending predicate for `sh:closed`.
    pub result_path: Option<Path>,
    /// The value that caused the result, where the component defines one.
    pub value: Option<Term>,
    /// `sh:resultMessage` values.
    pub messages: Vec<Literal>,
    /// Nested results explaining this one (`sh:detail`).
    pub details: Vec<ValidationResult>,
}

/// Prefixes used when writing a report as Turtle.
const REPORT_PREFIXES: [(&str, &str); 3] = [("sh", sh::NS), ("rdf", rdf::NS), ("xsd", xsd::NS)];

impl ValidationReport {
    /// The report as an RDF graph in the SHACL validation report vocabulary.
    ///
    /// Blank nodes are numbered from a counter, so the output is the same on
    /// every run.
    pub fn to_graph(&self) -> Graph {
        let mut triples = Vec::new();
        let mut counter = 0usize;
        let mut fresh = || {
            counter += 1;
            BlankNode::new_unchecked(format!("shrs{counter}"))
        };
        let report = fresh();
        triples.push(Triple::new(
            report.clone(),
            named(rdf::TYPE),
            named(sh::VALIDATION_REPORT),
        ));
        triples.push(Triple::new(
            report.clone(),
            named(sh::CONFORMS),
            Literal::new_typed_literal(self.conforms.to_string(), named(xsd::BOOLEAN)),
        ));
        for severity in self.conformance_disallows.iter().flatten() {
            triples.push(Triple::new(
                report.clone(),
                named(sh::CONFORMANCE_DISALLOWS),
                severity.clone(),
            ));
        }
        for result in &self.results {
            let node = result.write_rdf(&mut triples, &mut fresh);
            triples.push(Triple::new(report.clone(), named(sh::RESULT), node));
        }
        Graph::from_iter(triples)
    }

    /// The report as a Turtle document.
    pub fn to_turtle(&self) -> String {
        io::to_turtle(&self.to_graph(), &REPORT_PREFIXES)
    }
}

impl ValidationResult {
    fn write_rdf(&self, triples: &mut Vec<Triple>, fresh: &mut dyn FnMut() -> BlankNode) -> BlankNode {
        let node = fresh();
        let mut add = |predicate: &str, object: Term| {
            triples.push(Triple::new(node.clone(), named(predicate), object));
        };
        add(rdf::TYPE, named(sh::VALIDATION_RESULT).into());
        add(sh::FOCUS_NODE, self.focus_node.clone());
        add(sh::RESULT_SEVERITY, self.severity.clone().into());
        add(
            sh::SOURCE_CONSTRAINT_COMPONENT,
            self.source_constraint_component.clone().into(),
        );
        add(sh::SOURCE_SHAPE, self.source_shape.clone());
        if let Some(value) = &self.value {
            add(sh::VALUE, value.clone());
        }
        for message in &self.messages {
            add(sh::RESULT_MESSAGE, message.clone().into());
        }
        if let Some(path) = &self.result_path {
            let root = path.write_rdf(triples, fresh);
            triples.push(Triple::new(node.clone(), named(sh::RESULT_PATH), root));
        }
        for detail in &self.details {
            let child = detail.write_rdf(triples, fresh);
            triples.push(Triple::new(node.clone(), named(sh::DETAIL), child));
        }
        node
    }
}
