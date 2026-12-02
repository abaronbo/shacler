//! Python bindings for `shacl-rs`.
//!
//! The bindings are thin: text in, a report out. Result data is handed to
//! Python as the same structure as the JSON report, so the WebAssembly and
//! Python packages describe results identically.

use pyo3::exceptions::{PyException, PyTypeError, PyValueError};
use pyo3::prelude::*;
use shacl_rs::rdf::named;
use shacl_rs::report::{string_to_json, term_to_json, triples_to_json};
use shacl_rs::vocab::sh;
use shacl_rs::{Graph, NamedNode, Options, ValidationReport, io};

pyo3::create_exception!(
    shacl_rs,
    ShaclFailure,
    PyException,
    "Validation or the execution of rules could not be carried out, so there\n\
     is no result.\n\n\
     The `kind` attribute is one of 'illFormedShapesGraph', 'unsupportedRecursion',\n\
     'resourceLimit', 'nodeExpression', 'sparql', 'rule' or 'unsupported'."
);
pyo3::create_exception!(
    shacl_rs,
    ParseError,
    PyValueError,
    "The data or shapes text is not valid. The `source` attribute is 'data' or 'shapes'."
);

fn failure(py: Python<'_>, failure: &shacl_rs::Failure) -> PyErr {
    let error = ShaclFailure::new_err(failure.to_string());
    let _ = error.value(py).setattr("kind", failure.kind().code());
    error
}

fn parse(
    py: Python<'_>,
    source: &'static str,
    text: &str,
    format: &str,
    base_iri: Option<&str>,
) -> PyResult<Graph> {
    let graph = match format {
        "turtle" => py.detach(|| io::parse_turtle(text, base_iri)),
        "ntriples" => py.detach(|| io::parse_ntriples(text)),
        other => {
            return Err(PyValueError::new_err(format!(
                "unknown format '{other}': use 'turtle' or 'ntriples'"
            )));
        }
    };
    graph.map_err(|e| {
        let error = ParseError::new_err(format!("{source}: {e}"));
        let _ = error.value(py).setattr("source", source);
        error
    })
}

/// The limits of a run, which validation and the execution of rules share.
#[derive(Clone, Copy)]
struct Limits {
    max_depth: usize,
    max_rule_iterations: usize,
    max_inferred_triples: usize,
}

impl Limits {
    fn check(self) -> PyResult<Self> {
        for (name, value) in [
            ("max_depth", self.max_depth),
            ("max_rule_iterations", self.max_rule_iterations),
            ("max_inferred_triples", self.max_inferred_triples),
        ] {
            if value == 0 {
                return Err(PyValueError::new_err(format!("{name} must be at least 1")));
            }
        }
        Ok(self)
    }
}

/// The settings of the execution of rules.
fn engine_options(subclass_of_in_shapes_graph: bool, limits: Limits) -> PyResult<Options> {
    let limits = limits.check()?;
    Ok(Options {
        subclass_of_in_shapes_graph,
        max_depth: limits.max_depth,
        max_rule_iterations: limits.max_rule_iterations,
        max_inferred_triples: limits.max_inferred_triples,
        ..Options::default()
    })
}

/// The settings of a run, from the keyword arguments shared by the two
/// `validate` entry points.
fn options(
    allow_severity: Option<Vec<String>>,
    conformance_disallows: Option<Vec<String>>,
    subclass_of_in_shapes_graph: bool,
    details: bool,
    default_messages: bool,
    limits: Limits,
) -> PyResult<Options> {
    let defaults = Options::default();
    let mut disallows: Option<Vec<NamedNode>> = None;
    if let Some(allowed) = allow_severity {
        let known = [
            ("violation", sh::VIOLATION),
            ("warning", sh::WARNING),
            ("info", sh::INFO),
        ];
        if let Some(unknown) = allowed
            .iter()
            .find(|a| !known.iter().any(|(name, _)| name == a))
        {
            return Err(PyValueError::new_err(format!(
                "unknown severity '{unknown}' in allow_severity: use 'violation', 'warning' or 'info'"
            )));
        }
        disallows = Some(
            known
                .iter()
                .filter(|(name, _)| !allowed.iter().any(|a| a == name))
                .map(|(_, iri)| named(iri))
                .collect(),
        );
    }
    if let Some(iris) = conformance_disallows {
        let iris: Result<Vec<NamedNode>, _> = iris.into_iter().map(NamedNode::new).collect();
        disallows = Some(iris.map_err(|e| {
            PyValueError::new_err(format!("conformance_disallows: invalid IRI: {e}"))
        })?);
    }
    Ok(Options {
        conformance_disallows: disallows,
        default_messages,
        detail_depth: if details { defaults.detail_depth } else { 0 },
        ..engine_options(subclass_of_in_shapes_graph, limits)?
    })
}

/// Executes the rules and returns the inferred triples as a dict with
/// `triples` and `turtle`.
fn run_infer<'py>(
    py: Python<'py>,
    shapes: &shacl_rs::Shapes,
    data: &Graph,
    options: &Options,
    rule_sets: Option<Vec<String>>,
) -> PyResult<Bound<'py, PyAny>> {
    let rule_sets: Result<Vec<NamedNode>, _> = rule_sets
        .unwrap_or_default()
        .into_iter()
        .map(NamedNode::new)
        .collect();
    let rule_sets =
        rule_sets.map_err(|e| PyValueError::new_err(format!("rule_sets: invalid IRI: {e}")))?;
    let inferred = py
        .detach(|| shacl_rs::infer(data, shapes, options, &rule_sets))
        .map_err(|f| failure(py, &f))?;
    let result = loads(
        py,
        &format!("{{\"triples\":{}}}", triples_to_json(&inferred)),
    )?;
    result.set_item("turtle", io::to_turtle(&inferred, &[]))?;
    Ok(result)
}

/// A compiled shapes graph from text or from a `Shapes` object.
fn compiled(
    py: Python<'_>,
    shapes: &Bound<'_, PyAny>,
    format: &str,
    base_iri: Option<&str>,
) -> PyResult<shacl_rs::Shapes> {
    if let Ok(compiled) = shapes.cast::<Shapes>() {
        Ok(compiled.get().inner.clone())
    } else if let Ok(text) = shapes.extract::<String>() {
        let graph = parse(py, "shapes", &text, format, base_iri)?;
        Ok(py.detach(|| shacl_rs::Shapes::compile(&graph)))
    } else {
        Err(PyTypeError::new_err(
            "shapes must be a str or a shacl_rs.Shapes",
        ))
    }
}

fn run(
    py: Python<'_>,
    shapes: &shacl_rs::Shapes,
    data: &Graph,
    options: &Options,
) -> PyResult<Report> {
    // The engine holds no Python objects, so other threads can run meanwhile.
    py.detach(|| shacl_rs::validate(data, shapes, options))
        .map(|inner| Report { inner })
        .map_err(|f| failure(py, &f))
}

fn loads<'py>(py: Python<'py>, json: &str) -> PyResult<Bound<'py, PyAny>> {
    py.import("json")?.call_method1("loads", (json,))
}

/// A compiled shapes graph. Compile once, then validate any number of data
/// graphs with `validate`.
#[pyclass(module = "shacl_rs", frozen)]
struct Shapes {
    inner: shacl_rs::Shapes,
}

#[pymethods]
impl Shapes {
    #[new]
    #[pyo3(signature = (text, *, format = "turtle", base_iri = None))]
    fn new(py: Python<'_>, text: &str, format: &str, base_iri: Option<&str>) -> PyResult<Self> {
        let graph = parse(py, "shapes", text, format, base_iri)?;
        Ok(Self {
            inner: py.detach(|| shacl_rs::Shapes::compile(&graph)),
        })
    }

    /// The number of shapes found.
    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn __repr__(&self) -> String {
        format!("<shacl_rs.Shapes: {} shapes>", self.inner.len())
    }

    /// Shapes that cannot be used for validation, and why: a list of dicts
    /// with `shape` (a term), `message` and `unsupported`.
    fn diagnostics<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let items: Vec<String> = self
            .inner
            .diagnostics()
            .iter()
            .map(|d| {
                format!(
                    "{{\"shape\":{},\"message\":{},\"unsupported\":{}}}",
                    term_to_json(&d.shape),
                    string_to_json(&d.message),
                    d.unsupported
                )
            })
            .collect();
        loads(py, &format!("[{}]", items.join(",")))
    }

    /// Validates a data graph given as text.
    #[pyo3(signature = (data, *, data_format = "turtle", data_base_iri = None,
        allow_severity = None, conformance_disallows = None,
        subclass_of_in_shapes_graph = false, details = true, default_messages = true,
        max_depth = 256, max_rule_iterations = 1000, max_inferred_triples = 1_000_000))]
    #[allow(clippy::too_many_arguments)]
    fn validate(
        &self,
        py: Python<'_>,
        data: &str,
        data_format: &str,
        data_base_iri: Option<&str>,
        allow_severity: Option<Vec<String>>,
        conformance_disallows: Option<Vec<String>>,
        subclass_of_in_shapes_graph: bool,
        details: bool,
        default_messages: bool,
        max_depth: usize,
        max_rule_iterations: usize,
        max_inferred_triples: usize,
    ) -> PyResult<Report> {
        let options = options(
            allow_severity,
            conformance_disallows,
            subclass_of_in_shapes_graph,
            details,
            default_messages,
            Limits {
                max_depth,
                max_rule_iterations,
                max_inferred_triples,
            },
        )?;
        let data = parse(py, "data", data, data_format, data_base_iri)?;
        run(py, &self.inner, &data, &options)
    }

    /// Executes the inference rules of the shapes graph on a data graph
    /// given as text, and returns the inferred triples: a dict with
    /// `triples` (dicts with `subject`, `predicate` and `object`) and
    /// `turtle`.
    #[pyo3(signature = (data, *, data_format = "turtle", data_base_iri = None,
        rule_sets = None, subclass_of_in_shapes_graph = false,
        max_depth = 256, max_rule_iterations = 1000, max_inferred_triples = 1_000_000))]
    #[allow(clippy::too_many_arguments)]
    fn infer<'py>(
        &self,
        py: Python<'py>,
        data: &str,
        data_format: &str,
        data_base_iri: Option<&str>,
        rule_sets: Option<Vec<String>>,
        subclass_of_in_shapes_graph: bool,
        max_depth: usize,
        max_rule_iterations: usize,
        max_inferred_triples: usize,
    ) -> PyResult<Bound<'py, PyAny>> {
        let options = engine_options(
            subclass_of_in_shapes_graph,
            Limits {
                max_depth,
                max_rule_iterations,
                max_inferred_triples,
            },
        )?;
        let data = parse(py, "data", data, data_format, data_base_iri)?;
        run_infer(py, &self.inner, &data, &options, rule_sets)
    }
}

/// A validation report.
#[pyclass(module = "shacl_rs", frozen)]
struct Report {
    inner: ValidationReport,
}

#[pymethods]
impl Report {
    /// True if no result has a severity that breaks conformance.
    #[getter]
    fn conforms(&self) -> bool {
        self.inner.conforms
    }

    /// The severity IRIs that break conformance, or None for the default set.
    #[getter]
    fn conformance_disallows(&self) -> Option<Vec<String>> {
        self.inner
            .conformance_disallows
            .as_ref()
            .map(|set| set.iter().map(|s| s.as_str().to_owned()).collect())
    }

    /// The validation results, as a list of dicts.
    #[getter]
    fn results<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.to_dict(py)?.get_item("results")
    }

    /// The whole report as a dict: `conforms`, `conformanceDisallows`, `results`.
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        loads(py, &self.inner.to_json())
    }

    /// The report as a JSON string.
    fn to_json(&self) -> String {
        self.inner.to_json()
    }

    /// The report as Turtle, in the SHACL validation report vocabulary.
    fn to_turtle(&self) -> String {
        self.inner.to_turtle()
    }

    fn __len__(&self) -> usize {
        self.inner.results.len()
    }

    fn __repr__(&self) -> String {
        format!(
            "<shacl_rs.Report: conforms={}, {} results>",
            if self.inner.conforms { "True" } else { "False" },
            self.inner.results.len()
        )
    }
}

/// Validates data against shapes.
///
/// `data` is text. `shapes` is text or a compiled `Shapes` object.
#[pyfunction]
#[pyo3(signature = (data, shapes, *, data_format = "turtle", data_base_iri = None,
    shapes_format = "turtle", shapes_base_iri = None,
    allow_severity = None, conformance_disallows = None,
    subclass_of_in_shapes_graph = false, details = true, default_messages = true,
    max_depth = 256, max_rule_iterations = 1000, max_inferred_triples = 1_000_000))]
#[allow(clippy::too_many_arguments)]
fn validate(
    py: Python<'_>,
    data: &str,
    shapes: &Bound<'_, PyAny>,
    data_format: &str,
    data_base_iri: Option<&str>,
    shapes_format: &str,
    shapes_base_iri: Option<&str>,
    allow_severity: Option<Vec<String>>,
    conformance_disallows: Option<Vec<String>>,
    subclass_of_in_shapes_graph: bool,
    details: bool,
    default_messages: bool,
    max_depth: usize,
    max_rule_iterations: usize,
    max_inferred_triples: usize,
) -> PyResult<Report> {
    let options = options(
        allow_severity,
        conformance_disallows,
        subclass_of_in_shapes_graph,
        details,
        default_messages,
        Limits {
            max_depth,
            max_rule_iterations,
            max_inferred_triples,
        },
    )?;
    let compiled = compiled(py, shapes, shapes_format, shapes_base_iri)?;
    let data = parse(py, "data", data, data_format, data_base_iri)?;
    run(py, &compiled, &data, &options)
}

/// Executes the inference rules of a shapes graph on a data graph and
/// returns the inferred triples: a dict with `triples` and `turtle`.
///
/// `data` is text. `shapes` is text or a compiled `Shapes` object.
#[pyfunction]
#[pyo3(signature = (data, shapes, *, data_format = "turtle", data_base_iri = None,
    shapes_format = "turtle", shapes_base_iri = None, rule_sets = None,
    subclass_of_in_shapes_graph = false,
    max_depth = 256, max_rule_iterations = 1000, max_inferred_triples = 1_000_000))]
#[allow(clippy::too_many_arguments)]
fn infer<'py>(
    py: Python<'py>,
    data: &str,
    shapes: &Bound<'_, PyAny>,
    data_format: &str,
    data_base_iri: Option<&str>,
    shapes_format: &str,
    shapes_base_iri: Option<&str>,
    rule_sets: Option<Vec<String>>,
    subclass_of_in_shapes_graph: bool,
    max_depth: usize,
    max_rule_iterations: usize,
    max_inferred_triples: usize,
) -> PyResult<Bound<'py, PyAny>> {
    let options = engine_options(
        subclass_of_in_shapes_graph,
        Limits {
            max_depth,
            max_rule_iterations,
            max_inferred_triples,
        },
    )?;
    let compiled = compiled(py, shapes, shapes_format, shapes_base_iri)?;
    let data = parse(py, "data", data, data_format, data_base_iri)?;
    run_infer(py, &compiled, &data, &options, rule_sets)
}

#[pymodule(name = "shacl_rs")]
fn shacl_rs_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Shapes>()?;
    m.add_class::<Report>()?;
    m.add_function(wrap_pyfunction!(validate, m)?)?;
    m.add_function(wrap_pyfunction!(infer, m)?)?;
    m.add("ShaclFailure", m.py().get_type::<ShaclFailure>())?;
    m.add("ParseError", m.py().get_type::<ParseError>())?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
