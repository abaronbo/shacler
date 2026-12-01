//! A SHACL 1.2 validation engine.
//!
//! ```ignore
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

pub mod error;
pub mod io;
pub mod path;
pub mod rdf;
pub mod report;
pub mod vocab;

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
    /// How deeply shapes may nest before validation fails.
    pub max_depth: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            conformance_disallows: None,
            subclass_of_in_shapes_graph: false,
            max_depth: 256,
        }
    }
}

/// A compiled shapes graph.
#[derive(Clone, Debug)]
pub struct Shapes {
    _graph: Graph,
}

impl Shapes {
    /// Compiles a shapes graph.
    pub fn compile(graph: &Graph) -> Self {
        Self {
            _graph: graph.clone(),
        }
    }
}

/// Validates a data graph against compiled shapes.
pub fn validate(_data: &Graph, _shapes: &Shapes, _options: &Options) -> Result<ValidationReport, Failure> {
    Err(Failure::new(
        FailureKind::Unsupported,
        "validation is not implemented yet",
    ))
}
