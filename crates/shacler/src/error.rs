//! Failures: validation that could not produce a trustworthy answer.

use std::fmt;

use crate::rdf::Term;

/// Why validation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// A shape that was needed for validation breaks a SHACL syntax rule.
    IllFormedShapesGraph,
    /// Validation ran into recursion it cannot give a defined answer for.
    UnsupportedRecursion,
    /// A nesting-depth limit was reached.
    ResourceLimit,
    /// A node expression could not be evaluated.
    NodeExpression,
    /// A SPARQL query could not be evaluated, or one of its solutions binds
    /// `?failure` to true.
    Sparql,
    /// A rule cannot be executed: none of its rule types is one this engine
    /// knows, it asks for a rule processor this engine does not have, or it
    /// lacks a value for a parameter of its rule template. Also what a
    /// SPARQL-RL document that is not a rule set becomes as a failure
    /// (see [`crate::srl::Error`]).
    Rule,
    /// The shapes graph uses a feature this engine does not implement yet.
    Unsupported,
}

impl FailureKind {
    /// A stable identifier for the kind, for bindings and machine-readable
    /// output: `illFormedShapesGraph`, `unsupportedRecursion`,
    /// `resourceLimit`, `nodeExpression`, `sparql`, `rule` or `unsupported`.
    pub fn code(self) -> &'static str {
        match self {
            Self::IllFormedShapesGraph => "illFormedShapesGraph",
            Self::UnsupportedRecursion => "unsupportedRecursion",
            Self::ResourceLimit => "resourceLimit",
            Self::NodeExpression => "nodeExpression",
            Self::Sparql => "sparql",
            Self::Rule => "rule",
            Self::Unsupported => "unsupported",
        }
    }
}

impl fmt::Display for FailureKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::IllFormedShapesGraph => "ill-formed shapes graph",
            Self::UnsupportedRecursion => "unsupported recursion",
            Self::ResourceLimit => "resource limit reached",
            Self::NodeExpression => "node expression failure",
            Self::Sparql => "SPARQL failure",
            Self::Rule => "rule failure",
            Self::Unsupported => "unsupported feature",
        })
    }
}

/// A SHACL failure.
///
/// A failure is not a validation result: it means no report could be
/// produced, so the data is neither conforming nor non-conforming.
#[derive(Clone, Debug)]
pub struct Failure {
    // Boxed so that `Result<_, Failure>` stays one pointer wide; results are
    // passed through every level of a nested validation.
    details: Box<Details>,
}

#[derive(Clone, Debug)]
struct Details {
    kind: FailureKind,
    message: String,
    shape: Option<Term>,
    focus_node: Option<Term>,
}

impl Failure {
    /// A failure of the given kind.
    pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            details: Box::new(Details {
                kind,
                message: message.into(),
                shape: None,
                focus_node: None,
            }),
        }
    }

    /// The category of failure.
    pub fn kind(&self) -> FailureKind {
        self.details.kind
    }

    /// What went wrong.
    pub fn message(&self) -> &str {
        &self.details.message
    }

    /// The shape that was being processed, if known.
    pub fn shape(&self) -> Option<&Term> {
        self.details.shape.as_ref()
    }

    /// The focus node that was being validated, if known.
    pub fn focus_node(&self) -> Option<&Term> {
        self.details.focus_node.as_ref()
    }

    /// Puts what was being processed in front of the message.
    pub(crate) fn within(mut self, place: impl fmt::Display) -> Self {
        self.details.message = format!("{place}: {}", self.details.message);
        self
    }

    /// Records the focus node of a failure that has no location yet.
    pub(crate) fn at_focus(mut self, focus: &Term) -> Self {
        if self.details.shape.is_none() && self.details.focus_node.is_none() {
            self.details.focus_node = Some(focus.clone());
        }
        self
    }

    /// Records where the failure happened, keeping the innermost location.
    pub(crate) fn located(mut self, shape: &Term, focus: Option<&Term>) -> Self {
        if self.details.shape.is_none() {
            self.details.shape = Some(shape.clone());
            self.details.focus_node = focus.cloned();
        }
        self
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.details.kind, self.details.message)?;
        match (&self.details.shape, &self.details.focus_node) {
            (Some(shape), Some(focus)) => write!(f, " (shape {shape}, focus node {focus})"),
            (Some(shape), None) => write!(f, " (shape {shape})"),
            (None, Some(focus)) => write!(f, " (focus node {focus})"),
            (None, None) => Ok(()),
        }
    }
}

impl std::error::Error for Failure {}
