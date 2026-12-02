//! SPARQL-RL: rules written as text, `RULE { head } WHERE { body }`.
//!
//! A [`RuleSet`] is a document that has been parsed and prepared: every rule
//! is well-formed and the rules are stratified. [`infer`] evaluates it on a
//! data graph, the base graph, and returns the inference graph: the triples
//! of the `DATA` blocks and the triples the rules produce, without those the
//! base graph already has.
//!
//! ```
//! use shacl_rs::srl::{RuleSet, infer};
//! use shacl_rs::{Options, io};
//!
//! let rules = RuleSet::parse(
//!     "PREFIX : <http://example.com/>
//!      RULE { ?x :ancestor ?y } WHERE { ?x :parent ?y }
//!      RULE { ?x :ancestor ?z } WHERE { ?x :parent ?y . ?y :ancestor ?z }",
//!     None,
//! )?;
//! let data = io::parse_turtle(
//!     "@prefix : <http://example.com/> . :a :parent :b . :b :parent :c .",
//!     None,
//! )?;
//! # #[cfg(feature = "sparql")] // rules are evaluated on the SPARQL engine
//! # {
//! let inferred = infer(&data, &rules, &Options::default())?;
//! assert_eq!(inferred.len(), 3);
//! # }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The language is defined by the W3C draft "SPARQL 1.2 RL". It is not part
//! of a shapes graph: the rules of a shapes graph (`sh:rule`) are executed
//! by [`crate::infer`].

pub(crate) mod ast;
mod check;
mod lexer;
mod parser;

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::Options;
use crate::error::{Failure, FailureKind};
use crate::rdf::{BlankNode, Graph, NamedOrBlankNode, Term, Triple};
use crate::sparql::{Engine, QueryError, RuleQuery, RuleScope};

use ast::{Document, Node, TripleNode};

/// Which requirement a document does not meet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The document does not conform to the grammar.
    Syntax,
    /// A rule breaks a well-formedness condition: a variable is used where
    /// it has no value, or is set a second time.
    NotWellFormed,
    /// The rules cannot be stratified: a rule depends on itself through a
    /// negation, a group or a rule that is evaluated only once.
    NotStratified,
    /// The document has `IMPORTS`, which this engine does not resolve.
    Imports,
}

/// Why a document is not a rule set that can be evaluated.
#[derive(Clone, Debug)]
pub struct Error {
    kind: ErrorKind,
    message: String,
    position: Option<(usize, usize)>,
}

impl Error {
    /// Which requirement the document does not meet.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// What is wrong.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The line and column of a syntax error, both counted from 1.
    pub fn position(&self) -> Option<(usize, usize)> {
        self.position
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            ErrorKind::Syntax => "syntax error",
            ErrorKind::NotWellFormed => "rule that is not well-formed",
            ErrorKind::NotStratified => "rule set that cannot be stratified",
            ErrorKind::Imports => "unsupported feature",
        };
        match self.position {
            Some((line, column)) => {
                write!(
                    f,
                    "{what} at line {line}, column {column}: {}",
                    self.message
                )
            }
            None => write!(f, "{what}: {}", self.message),
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for Failure {
    /// A document that cannot be evaluated as a failure: of kind
    /// `unsupported` for `IMPORTS`, of kind `rule` otherwise.
    fn from(error: Error) -> Self {
        let kind = match error.kind {
            ErrorKind::Imports => FailureKind::Unsupported,
            ErrorKind::Syntax | ErrorKind::NotWellFormed | ErrorKind::NotStratified => {
                FailureKind::Rule
            }
        };
        Failure::new(kind, format!("SPARQL-RL rule set: {error}"))
    }
}

/// A SPARQL-RL rule set, ready to be evaluated on any number of data graphs.
///
/// Cloning is cheap.
#[derive(Clone, Debug)]
pub struct RuleSet {
    prepared: Arc<Prepared>,
}

#[derive(Debug)]
struct Prepared {
    document: Document,
    /// Which rule depends on which.
    dependencies: Vec<check::Dependency>,
    strata: Vec<check::Stratum>,
}

impl RuleSet {
    /// Parses a SPARQL-RL document and prepares it for evaluation.
    ///
    /// `base_iri` resolves relative IRI references until the document
    /// declares a base with `BASE`. A document that uses them without any
    /// base is a syntax error.
    ///
    /// The document has to conform to the grammar, every rule has to be
    /// well-formed, and the rules have to have a stratification. The kind
    /// of the error says which of these it is.
    pub fn parse(text: &str, base_iri: Option<&str>) -> Result<Self, Error> {
        let chars: Vec<char> = text.chars().collect();
        let document = parser::parse(&chars, base_iri).map_err(|error| {
            let before = &chars[..error.at.min(chars.len())];
            let line = 1 + before.iter().filter(|c| **c == '\n').count();
            let column = 1 + before.iter().rev().take_while(|c| **c != '\n').count();
            Error {
                kind: ErrorKind::Syntax,
                message: error.message,
                position: Some((line, column)),
            }
        })?;
        for rule in &document.rules {
            check::well_formed(rule).map_err(|message| Error {
                kind: ErrorKind::NotWellFormed,
                message: format!("{}: {message}", rule.label()),
                position: None,
            })?;
        }
        let edges = check::dependencies(&document.rules);
        let strata = check::stratify(&document.rules, &edges).map_err(|rule| Error {
            kind: ErrorKind::NotStratified,
            message: format!(
                "{} depends on itself, directly or through other rules, in a way that needs it to be complete first: through a NOT, a GROUP, or because a rule on the way has a SET, a GROUP, a blank node in its head or a variable in a triple term of its head",
                document.rules[rule].label()
            ),
            position: None,
        })?;
        if let Some(import) = document.imports.first() {
            return Err(Error {
                kind: ErrorKind::Imports,
                message: format!(
                    "IMPORTS <{}>: importing rule sets is not supported; put the rules into one document",
                    import.as_str()
                ),
                position: None,
            });
        }
        Ok(Self {
            prepared: Arc::new(Prepared {
                document,
                dependencies: edges,
                strata,
            }),
        })
    }

    /// Number of rules.
    pub fn len(&self) -> usize {
        self.prepared.document.rules.len()
    }

    /// True if the rule set has no rules. It can still have `DATA` blocks.
    pub fn is_empty(&self) -> bool {
        self.prepared.document.rules.is_empty()
    }

    /// The prefixes the document declares, as (prefix, namespace) pairs.
    pub fn prefixes(&self) -> &[(String, String)] {
        &self.prepared.document.prefixes
    }

    /// Number of stratification layers the rules are evaluated in.
    pub fn layers(&self) -> usize {
        self.prepared.strata.len()
    }
}

/// Evaluates a rule set on a data graph and returns the inference graph:
/// the triples of the `DATA` blocks and the triples the rules infer, without
/// the triples that are in the data graph.
///
/// The rules read the data graph together with what has been inferred so
/// far, layer by layer of a stratification: the rules that must run once
/// first (those with `SET` or `GROUP`, a blank node in the head, or a
/// variable in a triple term of the head), then the other rules of the
/// layer until they infer nothing new. `NOT GROUND` and `WHERE GROUND`
/// match the data graph alone.
///
/// `Err` is a failure of the evaluation: a function the engine does not
/// have, a build without SPARQL support, or more inferred triples than
/// [`Options::max_inferred_triples`]. [`Options::max_rule_iterations`] does
/// not apply: the rules that are evaluated repeatedly cannot create terms,
/// so they come to an end.
pub fn infer(data: &Graph, rule_set: &RuleSet, options: &Options) -> Result<Graph, Failure> {
    let Prepared {
        document,
        dependencies,
        strata,
    } = &*rule_set.prepared;
    let mut evaluation = Evaluation {
        base: data,
        graph: data.clone(),
        inferred: Graph::new(),
        limit: options.max_inferred_triples,
    };
    let mut blanks = HashMap::new();
    for triple in &document.data {
        if let Some(triple) = instantiate(triple, &|_| None, &mut blanks) {
            evaluation.add(&triple)?;
        }
    }
    if document.rules.is_empty() {
        return Ok(evaluation.inferred);
    }

    let scope = RuleScope::new(data);
    let mut queries = Vec::with_capacity(document.rules.len());
    for rule in &document.rules {
        // A rule without a head infers nothing, whatever its body matches.
        let query = if rule.head.is_empty() {
            None
        } else {
            Some(RuleQuery::new(rule, &scope).map_err(|error| {
                let QueryError {
                    message,
                    unsupported,
                } = error;
                let kind = if unsupported {
                    FailureKind::Unsupported
                } else {
                    FailureKind::Sparql
                };
                Failure::new(kind, message).within(rule.label())
            })?)
        };
        queries.push(query);
    }
    let engine = Engine::new(Vec::new(), scope);

    // Evaluates a rule once. Returns true if it inferred a new triple.
    let evaluate = |index: usize, evaluation: &mut Evaluation<'_>| -> Result<bool, Failure> {
        let rule = &document.rules[index];
        let Some(query) = &queries[index] else {
            return Ok(false);
        };
        let solutions = query
            .solutions(&engine, &evaluation.graph)
            .map_err(|message| Failure::new(FailureKind::Sparql, message).within(rule.label()))?;
        let mut changed = false;
        for solution in &solutions {
            // Each solution has blank nodes of its own.
            let mut blanks = HashMap::new();
            for template in &rule.head {
                let lookup = |name: &str| solution.get(name).cloned();
                if let Some(triple) = instantiate(template, &lookup, &mut blanks) {
                    changed |= evaluation.add(&triple)?;
                }
            }
        }
        Ok(changed)
    };

    // A rule is evaluated again only if a rule it depends on has inferred
    // something since: nothing else can change what its body matches.
    let mut pending = vec![false; document.rules.len()];
    for stratum in strata {
        for &index in &stratum.once {
            evaluate(index, &mut evaluation)?;
        }
        for &index in &stratum.general {
            pending[index] = true;
        }
        while stratum.general.iter().any(|&index| pending[index]) {
            for &index in &stratum.general {
                if !std::mem::take(&mut pending[index]) {
                    continue;
                }
                if evaluate(index, &mut evaluation)? {
                    for dependency in dependencies.iter().filter(|d| d.on == index) {
                        pending[dependency.rule] = true;
                    }
                }
            }
        }
        // Rules of later layers start from scratch when their turn comes.
        pending.fill(false);
    }
    Ok(evaluation.inferred)
}

/// The graphs of one evaluation.
struct Evaluation<'a> {
    base: &'a Graph,
    /// The evaluation graph: the base graph and what has been inferred.
    graph: Graph,
    /// The inference graph.
    inferred: Graph,
    /// How many triples may be inferred.
    limit: usize,
}

impl Evaluation<'_> {
    /// Adds a triple to the inference graph unless the evaluation graph has
    /// it. Returns true if it was added.
    fn add(&mut self, triple: &Triple) -> Result<bool, Failure> {
        if self.base.contains_triple(triple) || !self.inferred.insert(triple) {
            return Ok(false);
        }
        self.graph.insert(triple);
        if self.inferred.len() > self.limit {
            return Err(Failure::new(
                FailureKind::ResourceLimit,
                format!(
                    "the rules inferred more than {} triples (Options::max_inferred_triples)",
                    self.limit
                ),
            ));
        }
        Ok(true)
    }
}

/// The term a node stands for, given the values of the variables. Each
/// blank node of the syntax stands for one new blank node, kept in `blanks`.
///
/// `None` if a variable has no value, or if a triple term in the node is not
/// an RDF triple.
fn term(
    node: &Node,
    value: &dyn Fn(&str) -> Option<Term>,
    blanks: &mut HashMap<usize, BlankNode>,
) -> Option<Term> {
    Some(match node {
        Node::Iri(iri) => Term::NamedNode(iri.clone()),
        Node::Literal(literal) => Term::Literal(literal.clone()),
        Node::Blank(id) => Term::BlankNode(blanks.entry(*id).or_default().clone()),
        Node::Var(name) => value(name)?,
        Node::Triple(triple) => Term::Triple(Box::new(instantiate(triple, value, blanks)?)),
    })
}

/// The triple a triple template or a triple of a data block stands for.
///
/// `None` if it is not an RDF triple: the syntax allows a literal or a
/// triple term as the subject, and a variable can have any term as its
/// value.
fn instantiate(
    triple: &TripleNode,
    value: &dyn Fn(&str) -> Option<Term>,
    blanks: &mut HashMap<usize, BlankNode>,
) -> Option<Triple> {
    let subject = match term(&triple.subject, value, blanks)? {
        Term::NamedNode(iri) => NamedOrBlankNode::NamedNode(iri),
        Term::BlankNode(node) => NamedOrBlankNode::BlankNode(node),
        Term::Literal(_) | Term::Triple(_) => return None,
    };
    let Term::NamedNode(predicate) = term(&triple.predicate, value, blanks)? else {
        return None;
    };
    let object = term(&triple.object, value, blanks)?;
    Some(Triple::new(subject, predicate, object))
}
