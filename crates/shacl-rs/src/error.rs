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
    /// The shapes graph uses a feature this engine does not implement yet.
    Unsupported,
}

impl FailureKind {
    /// A stable identifier for the kind, for bindings and machine-readable
    /// output: `illFormedShapesGraph`, `unsupportedRecursion`,
    /// `resourceLimit`, `nodeExpression`, `sparql` or `unsupported`.
    pub fn code(self) -> &'static str {
        match self {
            Self::IllFormedShapesGraph => "illFormedShapesGraph",
            Self::UnsupportedRecursion => "unsupportedRecursion",
            Self::ResourceLimit => "resourceLimit",
            Self::NodeExpression => "nodeExpression",
            Self::Sparql => "sparql",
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
        if let Some(shape) = &self.details.shape {
            write!(f, " (shape {shape}")?;
            if let Some(focus) = &self.details.focus_node {
                write!(f, ", focus node {focus}")?;
            }
            f.write_str(")")?;
        }
        Ok(())
    }
}

impl std::error::Error for Failure {}
