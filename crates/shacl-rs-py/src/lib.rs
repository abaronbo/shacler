//! Python bindings for `shacl-rs`.
//!
//! The bindings are thin: text in, a report out. Result data is handed to
//! Python as the same structure as the JSON report, so the WebAssembly and
//! Python packages describe results identically.

use pyo3::exceptions::{PyException, PyTypeError, PyValueError};
use pyo3::prelude::*;
use shacl_rs::rdf::named;
use shacl_rs::report::{string_to_json, term_to_json};
use shacl_rs::vocab::sh;
use shacl_rs::{Graph, NamedNode, Options, ValidationReport, io};

pyo3::create_exception!(
    shacl_rs,
    ShaclFailure,
    PyException,
    "Validation could not be carried out, so there is no report.\n\n\
     The `kind` attribute is one of 'illFormedShapesGraph', 'unsupportedRecursion',\n\
     'resourceLimit', 'nodeExpression', 'sparql' or 'unsupported'."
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

/// The settings of a run, from the keyword arguments shared by the two
/// `validate` entry points.
fn options(
    allow_severity: Option<Vec<String>>,
    conformance_disallows: Option<Vec<String>>,
    subclass_of_in_shapes_graph: bool,
    details: bool,
    default_messages: bool,
    max_depth: usize,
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
    if max_depth == 0 {
        return Err(PyValueError::new_err("max_depth must be at least 1"));
    }
    Ok(Options {
        conformance_disallows: disallows,
        subclass_of_in_shapes_graph,
        max_depth,
        default_messages,
        detail_depth: if details { defaults.detail_depth } else { 0 },
    })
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
        max_depth = 256))]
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
    ) -> PyResult<Report> {
        let options = options(
            allow_severity,
            conformance_disallows,
            subclass_of_in_shapes_graph,
            details,
            default_messages,
            max_depth,
        )?;
        let data = parse(py, "data", data, data_format, data_base_iri)?;
        run(py, &self.inner, &data, &options)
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
    max_depth = 256))]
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
) -> PyResult<Report> {
    let options = options(
        allow_severity,
        conformance_disallows,
        subclass_of_in_shapes_graph,
        details,
        default_messages,
        max_depth,
    )?;
    let compiled = if let Ok(compiled) = shapes.cast::<Shapes>() {
        compiled.get().inner.clone()
    } else if let Ok(text) = shapes.extract::<String>() {
        let graph = parse(py, "shapes", &text, shapes_format, shapes_base_iri)?;
        py.detach(|| shacl_rs::Shapes::compile(&graph))
    } else {
        return Err(PyTypeError::new_err(
            "shapes must be a str or a shacl_rs.Shapes",
        ));
    };
    let data = parse(py, "data", data, data_format, data_base_iri)?;
    run(py, &compiled, &data, &options)
}

#[pymodule(name = "shacl_rs")]
fn shacl_rs_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Shapes>()?;
    m.add_class::<Report>()?;
    m.add_function(wrap_pyfunction!(validate, m)?)?;
    m.add("ShaclFailure", m.py().get_type::<ShaclFailure>())?;
    m.add("ParseError", m.py().get_type::<ParseError>())?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
