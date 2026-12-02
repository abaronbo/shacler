//! Loading W3C test manifests from the vendored `w3c/data-shapes` checkout.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use shacl_rs::rdf::{Graph, Term, is_iri};
use shacl_rs::vocab::rdf;

/// The IRI the published test suite lives under. Manifests are parsed with
/// this as their base, and IRIs below it are read from the local checkout.
pub const BASE: &str = "https://w3c.github.io/data-shapes/shacl12-test-suite/tests/";

/// The test-manifest vocabulary.
pub mod mf {
    pub const NS: &str = "http://www.w3.org/2001/sw/DataAccess/tests/test-manifest#";
    pub const INCLUDE: &str = "http://www.w3.org/2001/sw/DataAccess/tests/test-manifest#include";
    pub const ENTRIES: &str = "http://www.w3.org/2001/sw/DataAccess/tests/test-manifest#entries";
    pub const ACTION: &str = "http://www.w3.org/2001/sw/DataAccess/tests/test-manifest#action";
    pub const RESULT: &str = "http://www.w3.org/2001/sw/DataAccess/tests/test-manifest#result";
    pub const STATUS: &str = "http://www.w3.org/2001/sw/DataAccess/tests/test-manifest#status";
    pub const NAME: &str = "http://www.w3.org/2001/sw/DataAccess/tests/test-manifest#name";
}

/// The SHACL test vocabulary.
pub mod sht {
    pub const NS: &str = "http://www.w3.org/ns/shacl-test#";
    pub const VALIDATE: &str = "http://www.w3.org/ns/shacl-test#Validate";
    pub const EVAL_NODE_EXPR: &str = "http://www.w3.org/ns/shacl-test#EvalNodeExpr";
    pub const NODE_EXPR: &str = "http://www.w3.org/ns/shacl-test#nodeExpr";
    pub const FOCUS_NODE: &str = "http://www.w3.org/ns/shacl-test#focusNode";
    pub const IGNORE_ORDER: &str = "http://www.w3.org/ns/shacl-test#ignoreOrder";
    /// Prefix of the properties that give a scope variable its value.
    pub const SCOPE: &str = "http://www.w3.org/ns/shacl-test#scope-";
    pub const FAILURE: &str = "http://www.w3.org/ns/shacl-test#Failure";
    pub const DATA_GRAPH: &str = "http://www.w3.org/ns/shacl-test#dataGraph";
    pub const SHAPES_GRAPH: &str = "http://www.w3.org/ns/shacl-test#shapesGraph";
    pub const PROPOSED: &str = "http://www.w3.org/ns/shacl-test#proposed";
    pub const INFER: &str = "http://www.w3.org/ns/shacl-test#Infer";
    pub const EVAL_ORDER: &str = "http://www.w3.org/ns/shacl-test#EvalOrder";
    pub const ORDERING_CONTEXT: &str = "http://www.w3.org/ns/shacl-test#orderingContext";
    pub const PRESENTATION_ORDER: &str = "http://www.w3.org/ns/shacl-test#PresentationOrder";
    pub const ROLE_PRECEDENCE: &str = "http://www.w3.org/ns/shacl-test#RolePrecedence";
    pub const TABLE_COLUMN_ORDER: &str = "http://www.w3.org/ns/shacl-test#TableColumnOrder";
    pub const NODE_SHAPE: &str = "http://www.w3.org/ns/shacl-test#nodeShape";
    pub const PROPERTY_SHAPE: &str = "http://www.w3.org/ns/shacl-test#propertyShape";
    pub const PROPERTY_ROLE: &str = "http://www.w3.org/ns/shacl-test#propertyRole";
    pub const GROUP: &str = "http://www.w3.org/ns/shacl-test#group";
    pub const MEMBERS: &str = "http://www.w3.org/ns/shacl-test#members";
}

/// The IRI the SPARQL-RL tests are named under. Their manifests are files of
/// the suite like the others, but the tests have IRIs of their own.
pub const SRL_TESTS: &str = "https://w3c.github.io/rdf-tests/sparql-rl/";

/// The root manifest of the SPARQL-RL tests, which the main manifest does
/// not include.
pub const SRL_MANIFEST: &str =
    "https://w3c.github.io/data-shapes/shacl12-test-suite/tests/sparql-rl/manifest-sparql-rl.ttl";

/// The SPARQL-RL test vocabulary.
pub mod srlt {
    pub const NS: &str = "http://www.w3.org/ns/sparql-rl-tests#";
    pub const POSITIVE_SYNTAX: &str =
        "http://www.w3.org/ns/sparql-rl-tests#RulesPositiveSyntaxTest";
    pub const NEGATIVE_SYNTAX: &str =
        "http://www.w3.org/ns/sparql-rl-tests#RulesNegativeSyntaxTest";
    pub const POSITIVE_WELL_FORMEDNESS: &str =
        "http://www.w3.org/ns/sparql-rl-tests#RulesPositiveWellFormednessTest";
    pub const NEGATIVE_WELL_FORMEDNESS: &str =
        "http://www.w3.org/ns/sparql-rl-tests#RulesNegativeWellFormednessTest";
    pub const POSITIVE_STRATIFICATION: &str =
        "http://www.w3.org/ns/sparql-rl-tests#RulesPositiveStratificationTest";
    pub const NEGATIVE_STRATIFICATION: &str =
        "http://www.w3.org/ns/sparql-rl-tests#RulesNegativeStratificationTest";
    pub const EVAL: &str = "http://www.w3.org/ns/sparql-rl-tests#RulesEvalTest";
    pub const RULESET: &str = "http://www.w3.org/ns/sparql-rl-tests#ruleset";
    pub const DATA: &str = "http://www.w3.org/ns/sparql-rl-tests#data";
}

/// One entry of a manifest.
#[derive(Clone, Debug)]
pub struct TestCase {
    /// Path-like name relative to the tests folder, e.g. `core/node/and-001`.
    /// A SPARQL-RL test is named by its IRI below [`SRL_TESTS`], e.g.
    /// `sparql-rl/syntax/test_1`.
    pub id: String,
    /// The IRI of the test.
    pub iri: String,
    /// The value of `mf:name`, if the test has one.
    pub name: Option<String>,
    /// The test type IRI, e.g. `sht:Validate`.
    pub kind: String,
    /// True unless the test is marked `sht:proposed`.
    pub approved: bool,
    /// IRI of the manifest file that declares the test.
    pub file_iri: String,
    /// The parsed manifest file.
    pub graph: Graph,
    /// The test node in `graph`.
    pub node: Term,
}

/// Reads suite files by IRI, parsing each file once.
pub struct Loader {
    root: PathBuf,
    cache: HashMap<String, Graph>,
}

impl Loader {
    /// A loader for the suite checked out at `root` (the `tests` folder).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            cache: HashMap::new(),
        }
    }

    /// The local file an IRI under [`BASE`] maps to.
    pub fn local_path(&self, iri: &str) -> Result<PathBuf, String> {
        let rel = iri
            .strip_prefix(BASE)
            .ok_or_else(|| format!("<{iri}> is outside the test suite"))?;
        let rel = rel.split('#').next().unwrap_or(rel);
        Ok(self.root.join(rel))
    }

    /// The text of the file at `iri`.
    pub fn text(&self, iri: &str) -> Result<String, String> {
        let path = self.local_path(iri)?;
        std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The graph at `iri`, parsed with `iri` as its base.
    ///
    /// The same IRI always returns the same graph, so blank nodes keep their
    /// identity between a test's data graph and its expected report.
    pub fn graph(&mut self, iri: &str) -> Result<Graph, String> {
        if let Some(graph) = self.cache.get(iri) {
            return Ok(graph.clone());
        }
        let path = self.local_path(iri)?;
        let graph = parse_file(&path, iri)?;
        self.cache.insert(iri.to_owned(), graph.clone());
        Ok(graph)
    }

    /// Every test reachable from the manifest at `manifest_iri`, in manifest order.
    pub fn tests(&mut self, manifest_iri: &str) -> Result<Vec<TestCase>, String> {
        let mut tests = Vec::new();
        let mut visited = HashSet::new();
        self.collect(manifest_iri, &mut visited, &mut tests)?;
        Ok(tests)
    }

    fn collect(
        &mut self,
        file_iri: &str,
        visited: &mut HashSet<String>,
        tests: &mut Vec<TestCase>,
    ) -> Result<(), String> {
        if !visited.insert(file_iri.to_owned()) {
            return Ok(());
        }
        let graph = self.graph(file_iri)?;
        // mf:include is written both as repeated triples and as a list.
        let mut includes = Vec::new();
        for (_, object) in graph.with_predicate(mf::INCLUDE) {
            match graph.list(&object) {
                Some(members) if !is_iri(&object, rdf::NIL) && object.is_blank_node() => {
                    includes.extend(members)
                }
                _ => includes.push(object),
            }
        }
        let mut includes: Vec<String> = includes
            .into_iter()
            .filter_map(|t| match t {
                Term::NamedNode(n) => Some(n.into_string()),
                _ => None,
            })
            .collect();
        includes.sort();
        for include in includes {
            self.collect(&include, visited, tests)?;
        }
        for (_, list) in graph.with_predicate(mf::ENTRIES) {
            let entries = graph
                .list(&list)
                .ok_or_else(|| format!("mf:entries of <{file_iri}> is not a list"))?;
            for node in entries {
                let Term::NamedNode(iri) = &node else {
                    return Err(format!("test entry {node} in <{file_iri}> is not an IRI"));
                };
                let id = match iri.as_str().strip_prefix(SRL_TESTS) {
                    Some(rest) => format!("sparql-rl/{rest}"),
                    None => iri
                        .as_str()
                        .strip_prefix(BASE)
                        .unwrap_or(iri.as_str())
                        .to_owned(),
                };
                let name = match graph.object(&node, mf::NAME) {
                    Some(Term::Literal(name)) => Some(name.value().to_owned()),
                    _ => None,
                };
                let kind = graph
                    .types(&node)
                    .into_iter()
                    .find_map(|t| match t {
                        Term::NamedNode(n) => Some(n.into_string()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let approved = !graph
                    .objects(&node, mf::STATUS)
                    .iter()
                    .any(|s| is_iri(s, sht::PROPOSED));
                tests.push(TestCase {
                    id,
                    iri: iri.as_str().to_owned(),
                    name,
                    kind,
                    approved,
                    file_iri: file_iri.to_owned(),
                    graph: graph.clone(),
                    node,
                });
            }
        }
        Ok(())
    }
}

/// Parses a Turtle file with the given base IRI.
pub fn parse_file(path: &Path, base_iri: &str) -> Result<Graph, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    shacl_rs::io::parse_turtle(&text, Some(base_iri))
        .map_err(|e| format!("{}: {e}", path.display()))
}
