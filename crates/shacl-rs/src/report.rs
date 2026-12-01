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
    /// Builds a report from the results of a run.
    ///
    /// The results are put in a stable order (by focus node, then path,
    /// component, value and shape), so the same input gives the same report
    /// regardless of the order in which the graph index happens to yield nodes.
    pub(crate) fn new(
        mut results: Vec<ValidationResult>,
        disallowed: &[NamedNode],
        conformance_disallows: Option<Vec<NamedNode>>,
    ) -> Self {
        results.sort_by_cached_key(ValidationResult::sort_key);
        Self {
            conforms: !results.iter().any(|r| disallowed.contains(&r.severity)),
            results,
            conformance_disallows,
        }
    }

    /// The triples of the report in the SHACL validation report vocabulary,
    /// grouped by subject: the report first, then each result followed by
    /// its path.
    ///
    /// Blank nodes are numbered from a counter, so the output is the same on
    /// every run.
    pub fn triples(&self) -> Vec<Triple> {
        let mut triples = Vec::new();
        let mut counter = 0usize;
        let mut fresh = || {
            counter += 1;
            BlankNode::new_unchecked(format!("shrs{counter}"))
        };
        let report = fresh();
        let result_nodes: Vec<BlankNode> = self.results.iter().map(|_| fresh()).collect();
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
        for node in &result_nodes {
            triples.push(Triple::new(report.clone(), named(sh::RESULT), node.clone()));
        }
        for (result, node) in self.results.iter().zip(result_nodes) {
            result.write_rdf(node, &mut triples, &mut fresh);
        }
        triples
    }

    /// The report as an RDF graph.
    pub fn to_graph(&self) -> Graph {
        Graph::from_iter(self.triples())
    }

    /// The report as a Turtle document.
    pub fn to_turtle(&self) -> String {
        io::triples_to_turtle(&self.triples(), &REPORT_PREFIXES)
    }
}

impl ValidationResult {
    fn sort_key(&self) -> (String, String, String, String, String) {
        (
            self.focus_node.to_string(),
            self.result_path
                .as_ref()
                .map(Path::to_string)
                .unwrap_or_default(),
            self.source_constraint_component.as_str().to_owned(),
            self.value.as_ref().map(Term::to_string).unwrap_or_default(),
            self.source_shape.to_string(),
        )
    }

    fn write_rdf(
        &self,
        node: BlankNode,
        triples: &mut Vec<Triple>,
        fresh: &mut dyn FnMut() -> BlankNode,
    ) {
        // Path and detail structures go after the result's own triples, so
        // each subject's triples stay together.
        let mut nested = Vec::new();
        let mut add = |predicate: &str, object: Term| {
            triples.push(Triple::new(node.clone(), named(predicate), object));
        };
        add(rdf::TYPE, named(sh::VALIDATION_RESULT).into());
        add(sh::FOCUS_NODE, self.focus_node.clone());
        if let Some(path) = &self.result_path {
            add(sh::RESULT_PATH, path.write_rdf(&mut nested, fresh));
        }
        if let Some(value) = &self.value {
            add(sh::VALUE, value.clone());
        }
        add(sh::RESULT_SEVERITY, self.severity.clone().into());
        add(
            sh::SOURCE_CONSTRAINT_COMPONENT,
            self.source_constraint_component.clone().into(),
        );
        add(sh::SOURCE_SHAPE, self.source_shape.clone());
        for message in &self.messages {
            add(sh::RESULT_MESSAGE, message.clone().into());
        }
        for detail in &self.details {
            let child = fresh();
            add(sh::DETAIL, child.clone().into());
            detail.write_rdf(child, &mut nested, fresh);
        }
        triples.append(&mut nested);
    }
}
