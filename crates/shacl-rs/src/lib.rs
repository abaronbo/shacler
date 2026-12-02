//! A SHACL 1.2 engine: validation of data graphs against shapes graphs
//! ([`validate`]), the inference rules of shapes graphs ([`infer`]), and
//! rules written in SPARQL-RL ([`srl`]).
//!
//! ```
//! use shacl_rs::{Options, Shapes, io, validate};
//!
//! let shapes = io::parse_turtle(
//!     r#"@prefix sh: <http://www.w3.org/ns/shacl#> . @prefix ex: <http://example.com/> .
//!        ex:PersonShape a sh:NodeShape ; sh:targetClass ex:Person ;
//!            sh:property [ sh:path ex:name ; sh:minCount 1 ] ."#,
//!     None,
//! )?;
//! let data = io::parse_turtle(
//!     "@prefix ex: <http://example.com/> . ex:alice a ex:Person .",
//!     None,
//! )?;
//! let report = validate(&data, &Shapes::compile(&shapes), &Options::default())?;
//! assert!(!report.conforms);
//! assert_eq!(report.results.len(), 1);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The engine has no global state and does no I/O: graphs come in as values,
//! and the report comes back as plain data that can be turned into RDF.

mod compile;
pub mod error;
pub mod io;
mod ir;
pub mod literal;
pub mod message;
pub mod path;
pub mod rdf;
pub mod report;
#[cfg(feature = "sparql")]
mod sparql;
#[cfg(not(feature = "sparql"))]
#[path = "sparql_off.rs"]
mod sparql;
pub mod srl;
pub mod ui;
mod validate;
pub mod vocab;

use std::sync::Arc;

pub use error::{Failure, FailureKind};
pub use path::Path;
pub use rdf::{BlankNode, Graph, Literal, NamedNode, Term, Triple};
pub use report::{ValidationReport, ValidationResult};

/// Settings for a validation run.
#[derive(Clone, Debug)]
pub struct Options {
    /// Severities that make a focus node non-conforming. `None` is the
    /// default set: `sh:Violation`, `sh:Warning` and `sh:Info`.
    pub conformance_disallows: Option<Vec<NamedNode>>,
    /// Also read `rdfs:subClassOf` triples from the shapes graph when
    /// deciding whether a node is an instance of a class.
    pub subclass_of_in_shapes_graph: bool,
    /// How deeply shapes and node expressions may nest before validation
    /// fails with [`FailureKind::ResourceLimit`] instead of exhausting the
    /// stack.
    pub max_depth: usize,
    /// Give results a generated `sh:resultMessage` when their shape declares
    /// no `sh:message`.
    pub default_messages: bool,
    /// How many levels of `sh:detail` to collect: the results that explain
    /// why a value does not conform to the shape of `sh:node`, `sh:and`,
    /// `sh:or`, `sh:someValue`, `sh:memberShape` or `sh:reifierShape`.
    /// `0` turns details off.
    pub detail_depth: usize,
    /// How often the rules of one layer may be executed while they still
    /// infer triples. Reaching the limit fails with
    /// [`FailureKind::ResourceLimit`]; rules that create a blank node each
    /// time they run would otherwise never stop.
    pub max_rule_iterations: usize,
    /// How many triples rules may infer before the execution fails with
    /// [`FailureKind::ResourceLimit`].
    pub max_inferred_triples: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            conformance_disallows: None,
            subclass_of_in_shapes_graph: false,
            max_depth: 256,
            default_messages: true,
            detail_depth: 8,
            max_rule_iterations: 1_000,
            max_inferred_triples: 1_000_000,
        }
    }
}

/// A compiled shapes graph. Compile once, validate any number of data graphs.
///
/// Cloning is cheap.
#[derive(Clone, Debug)]
pub struct Shapes {
    compiled: Arc<ir::Compiled>,
}

/// A problem found in a shape while compiling.
#[derive(Clone, Debug)]
pub struct Diagnostic {
    /// The shape's node in the shapes graph.
    pub shape: Term,
    /// What is wrong with it.
    pub message: String,
    /// True if the shape uses a feature that is not implemented, false if it
    /// breaks a SHACL syntax rule.
    pub unsupported: bool,
}

impl Shapes {
    /// Compiles a shapes graph.
    ///
    /// Compilation always succeeds. A shape that breaks a syntax rule, or
    /// that needs a feature the engine does not have, is listed in
    /// [`Shapes::diagnostics`] and makes validation fail when it is used.
    pub fn compile(graph: &Graph) -> Self {
        Self {
            compiled: Arc::new(compile::compile(graph)),
        }
    }

    /// Number of shapes found in the graph.
    pub fn len(&self) -> usize {
        self.compiled.shapes.len()
    }

    /// True if the graph contains no shapes.
    pub fn is_empty(&self) -> bool {
        self.compiled.shapes.is_empty()
    }

    /// Shapes that cannot be used for validation, and why.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.compiled
            .shapes
            .iter()
            .filter_map(|shape| {
                let (message, unsupported) = match shape.problem.as_ref()? {
                    ir::Problem::IllFormed(m) => (m.clone(), false),
                    ir::Problem::Unsupported(m) => (m.clone(), true),
                };
                Some(Diagnostic {
                    shape: shape.node.clone(),
                    message,
                    unsupported,
                })
            })
            .collect()
    }
}

/// Validates a data graph against compiled shapes.
///
/// A shapes graph can ask for its inference rules to be executed first, with
/// `sh:entailment sh:RulesEntailment` or with a rule set as the value. The
/// data graph is then validated together with the triples the rules infer,
/// as [`infer`] returns them; the data graph itself stays as it is.
///
/// `Err` is a SHACL failure: validation could not be carried out, so there is
/// no report and the data is neither conforming nor non-conforming.
pub fn validate(
    data: &Graph,
    shapes: &Shapes,
    options: &Options,
) -> Result<ValidationReport, Failure> {
    validate::validate(data, &shapes.compiled, options)
}

/// Executes the inference rules of a shapes graph on a data graph and
/// returns the inferred triples: the triples the rules produce that the data
/// graph does not have.
///
/// `rule_sets` names the rule sets (`sh:RuleSet`) whose rules are executed,
/// together with those of the rule sets they include. Without any, all rules
/// of the shapes graph are executed.
///
/// The rules read the data graph together with what has been inferred so
/// far. They are executed layer by layer (`sh:layer`), and within a layer
/// again and again in the order of `sh:order` until nothing new is inferred;
/// rules with `sh:runOnce true` are executed once, before the others of
/// their layer. Triples that a rule marks with `sh:tempTriple true` are
/// dropped at the end.
///
/// `Err` is a failure of the execution, for example a rule whose type this
/// engine does not know, a query that is not valid SPARQL, or rules that do
/// not stop inferring within [`Options::max_rule_iterations`].
///
/// ```
/// use shacl_rs::{Options, Shapes, infer, io};
///
/// let shapes = io::parse_turtle(
///     r#"@prefix sh: <http://www.w3.org/ns/shacl#> . @prefix ex: <http://example.com/> .
///        ex:PersonShape a sh:NodeShape ; sh:targetClass ex:Person ;
///            sh:rule [ a sh:TripleRule ; sh:predicate ex:kind ; sh:object ex:Human ] ."#,
///     None,
/// )?;
/// let data = io::parse_turtle(
///     "@prefix ex: <http://example.com/> . ex:alice a ex:Person .",
///     None,
/// )?;
/// let inferred = infer(&data, &Shapes::compile(&shapes), &Options::default(), &[])?;
/// assert_eq!(inferred.len(), 1);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn infer(
    data: &Graph,
    shapes: &Shapes,
    options: &Options,
    rule_sets: &[NamedNode],
) -> Result<Graph, Failure> {
    let rule_sets: Vec<Term> = rule_sets.iter().cloned().map(Term::from).collect();
    validate::infer(data, &shapes.compiled, options, &rule_sets).map(|result| result.inferred)
}

/// A node expression of a shapes graph, ready to be evaluated.
///
/// Cloning is cheap.
#[derive(Clone, Debug)]
pub struct Expression {
    compiled: Arc<ir::Compiled>,
    expr: Arc<ir::Expr>,
}

impl Shapes {
    /// Compiles the node expression at `node`, a node of the shapes graph.
    ///
    /// An IRI, literal or triple term is a constant. A blank node is read
    /// from the shapes graph as a call of one of the functions of SHACL 1.2
    /// Node Expressions, or of a function the shapes graph declares.
    pub fn expression(&self, node: &Term) -> Result<Expression, Failure> {
        match compile::expression(&self.compiled, node) {
            Ok(expr) => Ok(Expression {
                compiled: Arc::clone(&self.compiled),
                expr: Arc::new(expr),
            }),
            Err(ir::Problem::IllFormed(message)) => {
                Err(Failure::new(FailureKind::IllFormedShapesGraph, message))
            }
            Err(ir::Problem::Unsupported(message)) => {
                Err(Failure::new(FailureKind::Unsupported, message))
            }
        }
    }
}

/// Evaluates a node expression against a data graph and returns its output
/// nodes, in order.
///
/// `focus_node` is the focus node of the evaluation; an expression that
/// needs one fails without it. `scope` gives the variables that
/// `shnex:var` can read, and that SPARQL-based expressions see pre-bound.
/// The shapes graph the expression was compiled from supplies the shapes
/// and functions it refers to.
///
/// `Err` is an evaluation failure: the expression has no output nodes, not
/// even an empty list.
pub fn evaluate(
    data: &Graph,
    expression: &Expression,
    options: &Options,
    focus_node: Option<&Term>,
    scope: &[(String, Term)],
) -> Result<Vec<Term>, Failure> {
    validate::evaluate(
        data,
        &expression.compiled,
        options,
        &expression.expr,
        focus_node,
        scope,
    )
}

/// Validates a single node against a single shape, ignoring the shape's
/// targets. As in [`validate`], rules that the shapes graph asks for with
/// `sh:entailment` are executed first.
pub fn validate_node(
    data: &Graph,
    shapes: &Shapes,
    options: &Options,
    focus_node: &Term,
    shape: &Term,
) -> Result<ValidationReport, Failure> {
    validate::validate_node(data, &shapes.compiled, options, focus_node, shape)
}
