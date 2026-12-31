//! Python bindings for `shacler`.
//!
//! The bindings are thin: text in, a report out. Result data is handed to
//! Python as the same structure as the JSON report, so the WebAssembly and
//! Python packages describe results identically.

use pyo3::exceptions::{PyException, PyTypeError, PyValueError};
use pyo3::prelude::*;
use shacler::rdf::named;
use shacler::report::{REPORT_PREFIXES, string_to_json, term_to_json, triples_to_json};
use shacler::vocab::sh;
use shacler::{Graph, NamedNode, Options, ValidationReport, io};

pyo3::create_exception!(
    shacler,
    ShaclFailure,
    PyException,
    "Validation or the execution of rules could not be carried out, so there\n\
     is no result.\n\n\
     The `kind` attribute is one of 'illFormedShapesGraph', 'unsupportedRecursion',\n\
     'resourceLimit', 'nodeExpression', 'sparql', 'rule' or 'unsupported'."
);
pyo3::create_exception!(
    shacler,
    ParseError,
    PyValueError,
    "The data, shapes or rules text is not valid. The `source` attribute is\n\
     'data', 'shapes' or 'rules', or None for `check_syntax`."
);

fn failure(py: Python<'_>, failure: &shacler::Failure) -> PyErr {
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
    let format = format_of(format)?;
    py.detach(|| io::parse(text, format, base_iri))
        .map_err(|e| {
            let error = ParseError::new_err(format!("{source}: {e}"));
            let _ = error.value(py).setattr("source", source);
            error
        })
}

/// A format name: 'turtle', 'ntriples', 'trig', 'jsonld' or 'rdfxml'.
fn format_of(name: &str) -> PyResult<io::Format> {
    name.parse().map_err(PyValueError::new_err)
}

/// A graph as text in the given format. A graph that the syntax cannot hold
/// (JSON-LD has no RDF 1.2 triple terms) is a `ShaclFailure` of kind
/// 'unsupported'.
fn write(
    py: Python<'_>,
    graph: &Graph,
    format: io::Format,
    prefixes: &[(&str, &str)],
) -> PyResult<String> {
    py.detach(|| io::serialize(graph, format, prefixes))
        .map_err(|e| {
            let error = ShaclFailure::new_err(e.to_string());
            let _ = error.value(py).setattr("kind", "unsupported");
            error
        })
}

/// Parses a text in the given format and returns the number of triples, as a
/// dict `{"triples": n}`. Raises `ParseError` (with `source` None) if the
/// text is not valid.
#[pyfunction]
#[pyo3(signature = (text, format = None, base_iri = None))]
fn check_syntax<'py>(
    py: Python<'py>,
    text: &str,
    format: Option<&str>,
    base_iri: Option<&str>,
) -> PyResult<Bound<'py, PyAny>> {
    let format = format_of(format.unwrap_or("turtle"))?;
    let graph = py
        .detach(|| io::parse(text, format, base_iri))
        .map_err(|e| {
            let error = ParseError::new_err(e.to_string());
            let _ = error.value(py).setattr("source", py.None());
            error
        })?;
    let result = pyo3::types::PyDict::new(py);
    result.set_item("triples", graph.len())?;
    Ok(result.into_any())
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
/// `triples`, `turtle` and `output`.
fn run_infer<'py>(
    py: Python<'py>,
    shapes: &shacler::Shapes,
    data: &Graph,
    options: &Options,
    rule_sets: Option<Vec<String>>,
    output_format: io::Format,
) -> PyResult<Bound<'py, PyAny>> {
    let rule_sets: Result<Vec<NamedNode>, _> = rule_sets
        .unwrap_or_default()
        .into_iter()
        .map(NamedNode::new)
        .collect();
    let rule_sets =
        rule_sets.map_err(|e| PyValueError::new_err(format!("rule_sets: invalid IRI: {e}")))?;
    let graph = py
        .detach(|| shacler::infer(data, shapes, options, &rule_sets))
        .map_err(|f| failure(py, &f))?;
    inferred(py, &graph, &[], output_format)
}

/// The inferred triples as a dict with `triples`, `turtle` and `output`.
fn inferred<'py>(
    py: Python<'py>,
    graph: &Graph,
    prefixes: &[(String, String)],
    output_format: io::Format,
) -> PyResult<Bound<'py, PyAny>> {
    let prefixes: Vec<(&str, &str)> = prefixes
        .iter()
        .map(|(prefix, namespace)| (prefix.as_str(), namespace.as_str()))
        .collect();
    let result = loads(py, &format!("{{\"triples\":{}}}", triples_to_json(graph)))?;
    result.set_item("turtle", io::to_turtle(graph, &prefixes))?;
    result.set_item("output", write(py, graph, output_format, &prefixes)?)?;
    Ok(result)
}

/// Parses a SPARQL-RL rule set. A syntax error is a `ParseError`; a rule set
/// that cannot be evaluated for another reason is a `ShaclFailure`.
fn parse_rules(
    py: Python<'_>,
    text: &str,
    base_iri: Option<&str>,
) -> PyResult<shacler::srl::RuleSet> {
    py.detach(|| shacler::srl::RuleSet::parse(text, base_iri))
        .map_err(|problem| {
            if problem.kind() == shacler::srl::ErrorKind::Syntax {
                let error = ParseError::new_err(format!("rules: {problem}"));
                let _ = error.value(py).setattr("source", "rules");
                error
            } else {
                failure(py, &problem.into())
            }
        })
}

/// A rule set from text or from a `RuleSet` object.
fn rule_set(
    py: Python<'_>,
    rules: &Bound<'_, PyAny>,
    base_iri: Option<&str>,
) -> PyResult<shacler::srl::RuleSet> {
    if let Ok(parsed) = rules.cast::<RuleSet>() {
        Ok(parsed.get().inner.clone())
    } else if let Ok(text) = rules.extract::<String>() {
        parse_rules(py, &text, base_iri)
    } else {
        Err(PyTypeError::new_err(
            "rules must be a str or a shacler.RuleSet",
        ))
    }
}

/// Evaluates a rule set and returns the inferred triples as a dict with
/// `triples`, `turtle` and `output`.
fn run_rules<'py>(
    py: Python<'py>,
    rules: &shacler::srl::RuleSet,
    data: &Graph,
    max_inferred_triples: usize,
    output_format: io::Format,
) -> PyResult<Bound<'py, PyAny>> {
    if max_inferred_triples == 0 {
        return Err(PyValueError::new_err(
            "max_inferred_triples must be at least 1",
        ));
    }
    let options = Options {
        max_inferred_triples,
        ..Options::default()
    };
    let graph = py
        .detach(|| shacler::srl::infer(data, rules, &options))
        .map_err(|f| failure(py, &f))?;
    inferred(py, &graph, rules.prefixes(), output_format)
}

/// A compiled shapes graph from text or from a `Shapes` object.
fn compiled(
    py: Python<'_>,
    shapes: &Bound<'_, PyAny>,
    format: &str,
    base_iri: Option<&str>,
) -> PyResult<shacler::Shapes> {
    if let Ok(compiled) = shapes.cast::<Shapes>() {
        Ok(compiled.get().inner.clone())
    } else if let Ok(text) = shapes.extract::<String>() {
        let graph = parse(py, "shapes", &text, format, base_iri)?;
        Ok(py.detach(|| shacler::Shapes::compile(&graph)))
    } else {
        Err(PyTypeError::new_err(
            "shapes must be a str or a shacler.Shapes",
        ))
    }
}

fn run(
    py: Python<'_>,
    shapes: &shacler::Shapes,
    data: &Graph,
    options: &Options,
    output_format: io::Format,
) -> PyResult<Report> {
    // The engine holds no Python objects, so other threads can run meanwhile.
    let inner = py
        .detach(|| shacler::validate(data, shapes, options))
        .map_err(|f| failure(py, &f))?;
    let output = if output_format == io::Format::Turtle {
        inner.to_turtle()
    } else {
        let graph: Graph = inner.triples().into_iter().collect();
        write(py, &graph, output_format, &REPORT_PREFIXES)?
    };
    Ok(Report { inner, output })
}

fn loads<'py>(py: Python<'py>, json: &str) -> PyResult<Bound<'py, PyAny>> {
    py.import("json")?.call_method1("loads", (json,))
}

/// A compiled shapes graph. Compile once, then validate any number of data
/// graphs with `validate`.
#[pyclass(module = "shacler", frozen)]
struct Shapes {
    inner: shacler::Shapes,
}

#[pymethods]
impl Shapes {
    #[new]
    #[pyo3(signature = (text, *, format = "turtle", base_iri = None))]
    fn new(py: Python<'_>, text: &str, format: &str, base_iri: Option<&str>) -> PyResult<Self> {
        let graph = parse(py, "shapes", text, format, base_iri)?;
        Ok(Self {
            inner: py.detach(|| shacler::Shapes::compile(&graph)),
        })
    }

    /// The number of shapes found.
    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn __repr__(&self) -> String {
        format!("<shacler.Shapes: {} shapes>", self.inner.len())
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
        max_depth = 256, max_rule_iterations = 1000, max_inferred_triples = 1_000_000, output_format = "turtle"))]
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
        output_format: &str,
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
        let output_format = format_of(output_format)?;
        let data = parse(py, "data", data, data_format, data_base_iri)?;
        run(py, &self.inner, &data, &options, output_format)
    }

    /// Executes the inference rules of the shapes graph on a data graph
    /// given as text, and returns the inferred triples: a dict with
    /// `triples` (dicts with `subject`, `predicate` and `object`), `turtle`
    /// and `output`, the same triples in the syntax of `output_format`.
    #[pyo3(signature = (data, *, data_format = "turtle", data_base_iri = None,
        rule_sets = None, subclass_of_in_shapes_graph = false,
        max_depth = 256, max_rule_iterations = 1000, max_inferred_triples = 1_000_000, output_format = "turtle"))]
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
        output_format: &str,
    ) -> PyResult<Bound<'py, PyAny>> {
        let options = engine_options(
            subclass_of_in_shapes_graph,
            Limits {
                max_depth,
                max_rule_iterations,
                max_inferred_triples,
            },
        )?;
        let output_format = format_of(output_format)?;
        let data = parse(py, "data", data, data_format, data_base_iri)?;
        run_infer(py, &self.inner, &data, &options, rule_sets, output_format)
    }
}

/// A SPARQL-RL rule set. Parse once, then evaluate it on any number of data
/// graphs with `infer`.
#[pyclass(module = "shacler", frozen)]
struct RuleSet {
    inner: shacler::srl::RuleSet,
}

#[pymethods]
impl RuleSet {
    #[new]
    #[pyo3(signature = (text, *, base_iri = None))]
    fn new(py: Python<'_>, text: &str, base_iri: Option<&str>) -> PyResult<Self> {
        Ok(Self {
            inner: parse_rules(py, text, base_iri)?,
        })
    }

    /// The number of rules.
    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn __repr__(&self) -> String {
        format!("<shacler.RuleSet: {} rules>", self.inner.len())
    }

    /// Evaluates the rule set on a data graph given as text, and returns
    /// the inferred triples: a dict with `triples` (dicts with `subject`,
    /// `predicate` and `object`), `turtle` and `output`, the same triples in
    /// the syntax of `output_format`.
    #[pyo3(signature = (data, *, data_format = "turtle", data_base_iri = None,
        max_inferred_triples = 1_000_000, output_format = "turtle"))]
    fn infer<'py>(
        &self,
        py: Python<'py>,
        data: &str,
        data_format: &str,
        data_base_iri: Option<&str>,
        max_inferred_triples: usize,
        output_format: &str,
    ) -> PyResult<Bound<'py, PyAny>> {
        let output_format = format_of(output_format)?;
        let data = parse(py, "data", data, data_format, data_base_iri)?;
        run_rules(py, &self.inner, &data, max_inferred_triples, output_format)
    }
}

/// A validation report.
#[pyclass(module = "shacler", frozen)]
struct Report {
    inner: ValidationReport,
    output: String,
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

    /// The report as a readable summary, one block per result.
    fn to_text(&self) -> String {
        self.inner.to_text()
    }

    /// The report graph in the syntax of the `output_format` argument of the
    /// call that made it (Turtle by default).
    #[getter]
    fn output(&self) -> &str {
        &self.output
    }

    fn __len__(&self) -> usize {
        self.inner.results.len()
    }

    fn __repr__(&self) -> String {
        format!(
            "<shacler.Report: conforms={}, {} results>",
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
    max_depth = 256, max_rule_iterations = 1000, max_inferred_triples = 1_000_000, output_format = "turtle"))]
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
    output_format: &str,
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
    let output_format = format_of(output_format)?;
    let data = parse(py, "data", data, data_format, data_base_iri)?;
    run(py, &compiled, &data, &options, output_format)
}

/// Executes the inference rules of a shapes graph on a data graph and
/// returns the inferred triples: a dict with `triples`, `turtle` and `output`.
///
/// `data` is text. `shapes` is text or a compiled `Shapes` object.
#[pyfunction]
#[pyo3(signature = (data, shapes, *, data_format = "turtle", data_base_iri = None,
    shapes_format = "turtle", shapes_base_iri = None, rule_sets = None,
    subclass_of_in_shapes_graph = false,
    max_depth = 256, max_rule_iterations = 1000, max_inferred_triples = 1_000_000, output_format = "turtle"))]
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
    output_format: &str,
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
    let output_format = format_of(output_format)?;
    let data = parse(py, "data", data, data_format, data_base_iri)?;
    run_infer(py, &compiled, &data, &options, rule_sets, output_format)
}

/// Evaluates a SPARQL-RL rule set on a data graph and returns the inferred
/// triples: a dict with `triples`, `turtle` and `output`.
///
/// `data` is text. `rules` is text or a `RuleSet` object.
#[pyfunction]
#[pyo3(signature = (data, rules, *, data_format = "turtle", data_base_iri = None,
    rules_base_iri = None, max_inferred_triples = 1_000_000, output_format = "turtle"))]
#[allow(clippy::too_many_arguments)]
fn infer_rules<'py>(
    py: Python<'py>,
    data: &str,
    rules: &Bound<'_, PyAny>,
    data_format: &str,
    data_base_iri: Option<&str>,
    rules_base_iri: Option<&str>,
    max_inferred_triples: usize,
    output_format: &str,
) -> PyResult<Bound<'py, PyAny>> {
    let rules = rule_set(py, rules, rules_base_iri)?;
    let output_format = format_of(output_format)?;
    let data = parse(py, "data", data, data_format, data_base_iri)?;
    run_rules(py, &rules, &data, max_inferred_triples, output_format)
}

#[pymodule(name = "shacler")]
fn shacler_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Shapes>()?;
    m.add_class::<RuleSet>()?;
    m.add_class::<Report>()?;
    m.add_function(wrap_pyfunction!(validate, m)?)?;
    m.add_function(wrap_pyfunction!(infer, m)?)?;
    m.add_function(wrap_pyfunction!(infer_rules, m)?)?;
    m.add_function(wrap_pyfunction!(check_syntax, m)?)?;
    m.add("ShaclFailure", m.py().get_type::<ShaclFailure>())?;
    m.add("ParseError", m.py().get_type::<ParseError>())?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
