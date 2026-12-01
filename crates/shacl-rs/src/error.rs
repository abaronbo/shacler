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
    /// The shapes graph uses a feature this engine does not implement yet.
    Unsupported,
}

impl fmt::Display for FailureKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::IllFormedShapesGraph => "ill-formed shapes graph",
            Self::UnsupportedRecursion => "unsupported recursion",
            Self::ResourceLimit => "resource limit reached",
            Self::NodeExpression => "node expression failure",
            Self::Unsupported => "unsupported feature",
        })
    }
}

/// A SHACL failure.
///
/// A failure is not a validation result: it means no report could be
/// produced, so the data is neither conforming nor non-conforming.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{kind}: {message}")]
pub struct Failure {
    /// The category of failure.
    pub kind: FailureKind,
    /// What went wrong.
    pub message: String,
    /// The shape being processed, if known.
    pub shape: Option<Term>,
    /// The focus node being validated, if known.
    pub focus_node: Option<Term>,
}

impl Failure {
    /// A failure of the given kind.
    pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            shape: None,
            focus_node: None,
        }
    }

    /// Records the shape, unless one is already recorded.
    pub fn at_shape(mut self, shape: &Term) -> Self {
        self.shape.get_or_insert_with(|| shape.clone());
        self
    }

    /// Records the focus node, unless one is already recorded.
    pub fn at_focus(mut self, focus: &Term) -> Self {
        self.focus_node.get_or_insert_with(|| focus.clone());
        self
    }
}
