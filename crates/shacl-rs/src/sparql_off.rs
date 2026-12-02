//! Stand-in for [`crate::sparql`] when the engine is built without the
//! `sparql` feature.
//!
//! It has the same items, so the rest of the engine compiles unchanged, but
//! no query can be made: the compiler checks [`AVAILABLE`] first and reports
//! shapes that need SPARQL as unsupported.

use std::collections::HashMap;

use crate::path::Path;
use crate::rdf::{Graph, NamedNode, Term, Triple};

/// False: this build cannot run SPARQL queries.
pub(crate) const AVAILABLE: bool = false;

const MESSAGE: &str = "this build of shacl-rs has no SPARQL support";

/// The functions a shapes graph declares for use in queries.
pub(crate) type Declared = HashMap<String, Vec<bool>>;

/// A function declared in the shapes graph as the evaluator would call it.
pub(crate) type CustomFunction = Box<dyn Fn(&[Option<Term>]) -> Option<Term> + Send + Sync>;

pub(crate) fn is_built_in(_iri: &str) -> bool {
    false
}

/// What the queries of rules see besides the data graph. Nothing in this
/// build, which runs no queries.
#[derive(Clone, Debug, Default)]
pub(crate) struct RuleScope(());

impl RuleScope {
    pub fn new(_base: &Graph) -> Self {
        Self(())
    }
}

/// The body of a SPARQL-RL rule as a query. Never constructed in this build.
#[derive(Clone, Debug)]
pub(crate) struct RuleQuery(());

impl RuleQuery {
    pub fn new(_rule: &crate::srl::ast::Rule, _scope: &RuleScope) -> Result<Self, QueryError> {
        Err(QueryError {
            message: MESSAGE.to_owned(),
            unsupported: true,
        })
    }

    pub fn solutions(&self, _engine: &Engine, _data: &Graph) -> Result<Vec<Solution>, String> {
        Err(MESSAGE.to_owned())
    }
}

/// Runs queries. In this build, every query fails.
pub(crate) struct Engine(());

impl Engine {
    pub fn new(_functions: Vec<(NamedNode, CustomFunction)>, _scope: RuleScope) -> Self {
        Self(())
    }

    pub fn call(
        &self,
        _data: &Graph,
        _function: &SparqlFunction,
        _arguments: &[Option<&Term>],
    ) -> Result<Option<Term>, String> {
        Err(MESSAGE.to_owned())
    }

    pub fn aggregate(
        &self,
        _data: &Graph,
        _aggregate: Aggregate,
        _values: &[Term],
    ) -> Result<Option<Term>, String> {
        Err(MESSAGE.to_owned())
    }

    pub fn order(&self, _data: &Graph, _keys: &[Option<Term>]) -> Result<Vec<usize>, String> {
        Err(MESSAGE.to_owned())
    }
}

/// The aggregates that node expressions take from SPARQL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aggregate {
    Min,
    Max,
    Sum,
}

/// A SPARQL function for node expressions. Never constructed in this build.
#[derive(Clone, Debug)]
pub(crate) struct SparqlFunction {
    pub name: String,
    pub handles_unbound: bool,
}

impl SparqlFunction {
    pub fn new(_name: &str, _arity: usize) -> Result<Self, String> {
        Err(MESSAGE.to_owned())
    }
}

/// The query forms SHACL uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Select,
    Ask,
    Construct,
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
        _declared: &Declared,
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
        _engine: &Engine,
        _data: &Graph,
        _bindings: &[(&str, &Term)],
    ) -> Result<Vec<Solution>, String> {
        Err(MESSAGE.to_owned())
    }

    pub fn ask(
        &self,
        _engine: &Engine,
        _data: &Graph,
        _bindings: &[(&str, &Term)],
    ) -> Result<bool, String> {
        Err(MESSAGE.to_owned())
    }

    pub fn construct(
        &self,
        _engine: &Engine,
        _data: &Graph,
        _bindings: &[(&str, &Term)],
    ) -> Result<Vec<Triple>, String> {
        Err(MESSAGE.to_owned())
    }
}
