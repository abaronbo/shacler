//! Stand-in for [`crate::sparql`] when the engine is built without the
//! `sparql` feature.
//!
//! It has the same items, so the rest of the engine compiles unchanged, but
//! no query can be made: the compiler checks [`AVAILABLE`] first and reports
//! shapes that need SPARQL as unsupported.

use crate::path::Path;
use crate::rdf::{Graph, Term};

/// False: this build cannot run SPARQL queries.
pub(crate) const AVAILABLE: bool = false;

const MESSAGE: &str = "this build of shacl-rs has no SPARQL support";

/// The two query forms SHACL uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Select,
    Ask,
}

/// Why a query from a shapes graph cannot be used.
#[derive(Clone, Debug)]
pub(crate) struct QueryError {
    pub message: String,
    pub unsupported: bool,
}

impl QueryError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unsupported: false,
        }
    }
}

/// A query from a shapes graph. Never constructed in this build.
#[derive(Clone, Debug)]
pub(crate) struct Query(());

/// One row of a SELECT result.
#[derive(Clone, Debug, Default)]
pub(crate) struct Solution(());

impl Solution {
    pub fn get(&self, _name: &str) -> Option<&Term> {
        None
    }
}

pub(crate) fn is_variable_name(_name: &str) -> bool {
    false
}

impl Query {
    pub fn parse(
        _text: &str,
        _prefixes: &[(String, String)],
        _form: Form,
        _prebound: &[&str],
    ) -> Result<Self, QueryError> {
        Err(QueryError {
            message: MESSAGE.to_owned(),
            unsupported: true,
        })
    }

    pub fn projected(&self) -> &[String] {
        &[]
    }

    pub fn projects(&self, _name: &str) -> bool {
        false
    }

    pub fn with_path(&self, _path: &Path) -> Self {
        self.clone()
    }

    pub fn select(
        &self,
        _data: &Graph,
        _bindings: &[(&str, &Term)],
    ) -> Result<Vec<Solution>, String> {
        Err(MESSAGE.to_owned())
    }

    pub fn ask(&self, _data: &Graph, _bindings: &[(&str, &Term)]) -> Result<bool, String> {
        Err(MESSAGE.to_owned())
    }
}
