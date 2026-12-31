//! JavaScript bindings for `shacler`, compiled to WebAssembly.
//!
//! The bindings are deliberately thin: text in, a plain JavaScript object
//! out. See the TypeScript declarations below for the shape of the API.

use js_sys::{Array, Error, JSON, Object, Reflect};
use shacler::rdf::named;
use shacler::report::{REPORT_PREFIXES, string_to_json, term_to_json, triples_to_json};
use shacler::vocab::sh;
use shacler::{Graph, NamedNode, Options, io};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TYPES: &str = r#"
/** An RDF term. */
export type Term =
  | { type: "iri"; value: string }
  | { type: "bnode"; value: string }
  | { type: "literal"; value: string; datatype: string; language?: string; direction?: "ltr" | "rtl" }
  | { type: "triple"; subject: Term; predicate: Term; object: Term };

export type Severity = "violation" | "warning" | "info";
/**
 * An RDF syntax. "trig" is read into one graph: the default graph and all
 * named graphs are merged. JSON-LD documents cannot load remote contexts:
 * one that needs a remote @context is a syntax error.
 */
export type Format = "turtle" | "ntriples" | "trig" | "jsonld" | "rdfxml";

export interface ShapesOptions {
  /** Syntax of the shapes text. Default: "turtle". */
  format?: Format;
  /** Base IRI for relative IRIs in the shapes text. */
  baseIri?: string;
}

export interface ValidateOptions {
  /** Syntax of the data text. Default: "turtle". */
  dataFormat?: Format;
  /** Base IRI for relative IRIs in the data text. */
  dataBaseIri?: string;
  /** Severities that are reported but do not make the data non-conforming. */
  allowSeverity?: Severity[];
  /** The exact set of severity IRIs that make data non-conforming. Overrides allowSeverity. */
  conformanceDisallows?: string[];
  /** Also read rdfs:subClassOf triples from the shapes graph. Default: false. */
  subclassOfInShapesGraph?: boolean;
  /** Explain results with nested results (sh:detail). Default: true. */
  details?: boolean;
  /** Generate a message for results whose shape declares none. Default: true. */
  defaultMessages?: boolean;
  /** How deeply shapes may nest before validation fails. Default: 256. */
  maxDepth?: number;
  /** How often the rules of a layer may be executed while they still infer triples. Default: 1000. */
  maxRuleIterations?: number;
  /** How many triples rules may infer. Default: 1000000. */
  maxInferredTriples?: number;
  /** Syntax of the `output` field of the report. Default: "turtle". */
  outputFormat?: Format;
}

export interface InferOptions {
  /** Syntax of the data text. Default: "turtle". */
  dataFormat?: Format;
  /** Base IRI for relative IRIs in the data text. */
  dataBaseIri?: string;
  /** IRIs of the rule sets (sh:RuleSet) to execute, with the rule sets they include. Default: all rules of the shapes graph. */
  ruleSets?: string[];
  /** Also read rdfs:subClassOf triples from the shapes graph. Default: false. */
  subclassOfInShapesGraph?: boolean;
  /** How deeply shapes may nest before the execution fails. Default: 256. */
  maxDepth?: number;
  /** How often the rules of a layer may be executed while they still infer triples. Default: 1000. */
  maxRuleIterations?: number;
  /** How many triples rules may infer. Default: 1000000. */
  maxInferredTriples?: number;
  /** Syntax of the `output` field of the result. Default: "turtle". */
  outputFormat?: Format;
}

/** Options of the one-call `infer` function. */
export interface InferTextOptions extends InferOptions {
  /** Syntax of the shapes text. Default: "turtle". */
  shapesFormat?: Format;
  /** Base IRI for relative IRIs in the shapes text. */
  shapesBaseIri?: string;
}

export interface RuleSetOptions {
  /** Base IRI for relative IRIs in the rule set, until it declares one with BASE. */
  baseIri?: string;
}

export interface RuleSetInferOptions {
  /** Syntax of the data text. Default: "turtle". */
  dataFormat?: Format;
  /** Base IRI for relative IRIs in the data text. */
  dataBaseIri?: string;
  /** How many triples rules may infer. Default: 1000000. */
  maxInferredTriples?: number;
  /** Syntax of the `output` field of the result. Default: "turtle". */
  outputFormat?: Format;
}

/** Options of the one-call `inferRules` function. */
export interface RuleSetInferTextOptions extends RuleSetInferOptions {
  /** Base IRI for relative IRIs in the rule set, until it declares one with BASE. */
  rulesBaseIri?: string;
}

export interface Triple {
  subject: Term;
  predicate: Term;
  object: Term;
}

/** What the rules of a shapes graph, or a SPARQL-RL rule set, infer from a data graph. */
export interface Inferred {
  /** The inferred triples: those the rules produce that the data graph does not have. */
  triples: Triple[];
  /** The same triples as Turtle. */
  turtle: string;
  /** The same triples in the syntax of the `outputFormat` option (Turtle by default). */
  output: string;
}

/** Options of the one-call `validate` function. */
export interface ValidateTextOptions extends ValidateOptions {
  /** Syntax of the shapes text. Default: "turtle". */
  shapesFormat?: Format;
  /** Base IRI for relative IRIs in the shapes text. */
  shapesBaseIri?: string;
}

export interface ValidationResult {
  focusNode: Term;
  /** The path as a SPARQL property path, or null. */
  resultPath: string | null;
  value: Term | null;
  /** Severity IRI, e.g. "http://www.w3.org/ns/shacl#Violation". */
  severity: string;
  /** Constraint component IRI. */
  sourceConstraintComponent: string;
  /** The `sh:sparql` constraint or `sh:expression` that produced the result, the shape that `sh:nodeByExpression` computed, or null. */
  sourceConstraint: Term | null;
  sourceShape: Term;
  messages: { value: string; language?: string }[];
  /** True if the message was generated because the shape declares none. */
  generatedMessage: boolean;
  /** Results that explain this one. */
  details: ValidationResult[];
}

export interface ValidationReport {
  conforms: boolean;
  /** The severities that break conformance, or null for the default set. */
  conformanceDisallows: string[] | null;
  results: ValidationResult[];
  /** The report as Turtle, in the SHACL validation report vocabulary. */
  turtle: string;
  /** The report graph in the syntax of the `outputFormat` option (Turtle by default). */
  output: string;
  /** The report as a readable summary, one block per result. */
  text: string;
}

/** The result of `checkSyntax`. */
export interface SyntaxCheck {
  /** The number of triples of the parsed graph. */
  triples: number;
}

/** A shape that cannot be used for validation. */
export interface Diagnostic {
  shape: Term;
  message: string;
  /** True if the shape needs a feature that is not implemented; false if it breaks a syntax rule. */
  unsupported: boolean;
}

/**
 * Errors thrown by this module are `Error` objects with:
 * - `name`: "ShaclParseError" (with `source`: "data" | "shapes" | "rules",
 *   except from `checkSyntax`, which sets none) for a syntax error in the
 *   input, or "ShaclFailure" when validation or the execution of rules could
 *   not be carried out, or when the result cannot be written in the
 *   requested `outputFormat` (kind "unsupported": JSON-LD cannot hold RDF 1.2
 *   triple terms);
 * - `kind`: "parse", "illFormedShapesGraph", "unsupportedRecursion",
 *   "resourceLimit", "nodeExpression", "sparql", "rule" or "unsupported".
 *
 * A SPARQL-RL rule set with a rule that is not well-formed, or with rules
 * that cannot be stratified, is a "ShaclFailure" of kind "rule".
 */
export interface ShaclError extends Error {
  kind: string;
  source?: "data" | "shapes" | "rules";
}
"#;

/// A JavaScript `Error` with a `name` and a `kind`.
fn error(name: &str, kind: &str, message: &str) -> Error {
    let error = Error::new(message);
    error.set_name(name);
    let _ = Reflect::set(&error, &"kind".into(), &kind.into());
    error
}

fn parse_error(source: &str, problem: &io::ParseError) -> JsValue {
    let error = error("ShaclParseError", "parse", &format!("{source}: {problem}"));
    let _ = Reflect::set(&error, &"source".into(), &source.into());
    error.into()
}

fn failure(failure: &shacler::Failure) -> JsValue {
    error("ShaclFailure", failure.kind().code(), &failure.to_string()).into()
}

fn type_error(message: &str) -> JsValue {
    js_sys::TypeError::new(message).into()
}

/// An optional property of an options object. `undefined` and `null` count
/// as absent, and so does a missing options object.
fn option(options: &JsValue, key: &str) -> Option<JsValue> {
    if options.is_undefined() || options.is_null() {
        return None;
    }
    Reflect::get(options, &key.into())
        .ok()
        .filter(|value| !value.is_undefined() && !value.is_null())
}

fn string_option(options: &JsValue, key: &str) -> Result<Option<String>, JsValue> {
    match option(options, key) {
        None => Ok(None),
        Some(value) => value
            .as_string()
            .map(Some)
            .ok_or_else(|| type_error(&format!("{key} must be a string"))),
    }
}

fn bool_option(options: &JsValue, key: &str) -> Result<Option<bool>, JsValue> {
    match option(options, key) {
        None => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| type_error(&format!("{key} must be a boolean"))),
    }
}

fn strings_option(options: &JsValue, key: &str) -> Result<Option<Vec<String>>, JsValue> {
    let Some(value) = option(options, key) else {
        return Ok(None);
    };
    if !Array::is_array(&value) {
        return Err(type_error(&format!("{key} must be an array of strings")));
    }
    Array::from(&value)
        .iter()
        .map(|item| {
            item.as_string()
                .ok_or_else(|| type_error(&format!("{key} must be an array of strings")))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// A format name from the caller; `None` means Turtle.
fn format_of(name: Option<&str>) -> Result<io::Format, JsValue> {
    name.map_or(Ok(io::Format::Turtle), |name| {
        name.parse().map_err(|message: String| type_error(&message))
    })
}

fn parse(
    source: &str,
    text: &str,
    format: Option<String>,
    base_iri: Option<String>,
) -> Result<Graph, JsValue> {
    io::parse(text, format_of(format.as_deref())?, base_iri.as_deref())
        .map_err(|e| parse_error(source, &e))
}

/// The `outputFormat` option; Turtle if absent.
fn output_format(options: &JsValue) -> Result<io::Format, JsValue> {
    format_of(string_option(options, "outputFormat")?.as_deref())
}

/// A graph as text in the `outputFormat` of the options.
fn output(graph: &Graph, options: &JsValue, prefixes: &[(&str, &str)]) -> Result<String, JsValue> {
    let format = output_format(options)?;
    io::serialize(graph, format, prefixes)
        .map_err(|e| error("ShaclFailure", "unsupported", &e.to_string()).into())
}

fn run_options(options: &JsValue) -> Result<Options, JsValue> {
    let defaults = Options::default();
    let mut conformance_disallows: Option<Vec<NamedNode>> = None;
    if let Some(allowed) = strings_option(options, "allowSeverity")? {
        let mut disallowed = Vec::new();
        for (name, iri) in [
            ("violation", sh::VIOLATION),
            ("warning", sh::WARNING),
            ("info", sh::INFO),
        ] {
            if !allowed.iter().any(|a| a == name) {
                disallowed.push(named(iri));
            }
        }
        if let Some(unknown) = allowed
            .iter()
            .find(|a| !["violation", "warning", "info"].contains(&a.as_str()))
        {
            return Err(type_error(&format!(
                "unknown severity \"{unknown}\" in allowSeverity"
            )));
        }
        conformance_disallows = Some(disallowed);
    }
    if let Some(iris) = strings_option(options, "conformanceDisallows")? {
        let iris: Result<Vec<NamedNode>, _> = iris.into_iter().map(NamedNode::new).collect();
        conformance_disallows =
            Some(iris.map_err(|e| type_error(&format!("conformanceDisallows: invalid IRI: {e}")))?);
    }
    Ok(Options {
        conformance_disallows,
        default_messages: bool_option(options, "defaultMessages")?
            .unwrap_or(defaults.default_messages),
        detail_depth: match bool_option(options, "details")? {
            Some(false) => 0,
            _ => defaults.detail_depth,
        },
        ..engine_options(options)?
    })
}

/// A count that must be a positive integer.
fn count_option(options: &JsValue, key: &str, default: usize) -> Result<usize, JsValue> {
    match option(options, key) {
        None => Ok(default),
        Some(value) => match value.as_f64() {
            Some(n) if n >= 1.0 && n.fract() == 0.0 => Ok(n as usize),
            _ => Err(type_error(&format!("{key} must be a positive integer"))),
        },
    }
}

/// The settings that validation and the execution of rules share.
fn engine_options(options: &JsValue) -> Result<Options, JsValue> {
    let defaults = Options::default();
    Ok(Options {
        subclass_of_in_shapes_graph: bool_option(options, "subclassOfInShapesGraph")?
            .unwrap_or(defaults.subclass_of_in_shapes_graph),
        max_depth: count_option(options, "maxDepth", defaults.max_depth)?,
        max_rule_iterations: count_option(
            options,
            "maxRuleIterations",
            defaults.max_rule_iterations,
        )?,
        max_inferred_triples: count_option(
            options,
            "maxInferredTriples",
            defaults.max_inferred_triples,
        )?,
        ..defaults
    })
}

fn run_infer(shapes: &shacler::Shapes, data: &str, options: &JsValue) -> Result<JsValue, JsValue> {
    let data = parse(
        "data",
        data,
        string_option(options, "dataFormat")?,
        string_option(options, "dataBaseIri")?,
    )?;
    let rule_sets: Result<Vec<NamedNode>, _> = strings_option(options, "ruleSets")?
        .unwrap_or_default()
        .into_iter()
        .map(NamedNode::new)
        .collect();
    let rule_sets = rule_sets.map_err(|e| type_error(&format!("ruleSets: invalid IRI: {e}")))?;
    let graph = shacler::infer(&data, shapes, &engine_options(options)?, &rule_sets)
        .map_err(|f| failure(&f))?;
    inferred(&graph, &[], options)
}

/// The inferred triples as an object with `triples`, `turtle` and `output`.
fn inferred(
    graph: &Graph,
    prefixes: &[(String, String)],
    options: &JsValue,
) -> Result<JsValue, JsValue> {
    let prefixes: Vec<(&str, &str)> = prefixes
        .iter()
        .map(|(prefix, namespace)| (prefix.as_str(), namespace.as_str()))
        .collect();
    let object = JSON::parse(&format!("{{\"triples\":{}}}", triples_to_json(graph)))?;
    Reflect::set(
        &object,
        &"turtle".into(),
        &io::to_turtle(graph, &prefixes).into(),
    )?;
    let written = output(graph, options, &prefixes)?;
    Reflect::set(&object, &"output".into(), &written.into())?;
    Ok(object)
}

/// Parses a SPARQL-RL rule set. A syntax error is a `ShaclParseError`; a
/// rule set that cannot be evaluated for another reason is a `ShaclFailure`.
fn parse_rules(text: &str, base_iri: Option<String>) -> Result<shacler::srl::RuleSet, JsValue> {
    shacler::srl::RuleSet::parse(text, base_iri.as_deref()).map_err(|problem| {
        if problem.kind() == shacler::srl::ErrorKind::Syntax {
            let error = error("ShaclParseError", "parse", &format!("rules: {problem}"));
            let _ = Reflect::set(&error, &"source".into(), &"rules".into());
            error.into()
        } else {
            failure(&problem.into())
        }
    })
}

fn run_rules(
    rules: &shacler::srl::RuleSet,
    data: &str,
    options: &JsValue,
) -> Result<JsValue, JsValue> {
    let data = parse(
        "data",
        data,
        string_option(options, "dataFormat")?,
        string_option(options, "dataBaseIri")?,
    )?;
    let defaults = Options::default();
    let engine = Options {
        max_inferred_triples: count_option(
            options,
            "maxInferredTriples",
            defaults.max_inferred_triples,
        )?,
        ..defaults
    };
    let graph = shacler::srl::infer(&data, rules, &engine).map_err(|f| failure(&f))?;
    inferred(&graph, rules.prefixes(), options)
}

fn run(shapes: &shacler::Shapes, data: &str, options: &JsValue) -> Result<JsValue, JsValue> {
    let data = parse(
        "data",
        data,
        string_option(options, "dataFormat")?,
        string_option(options, "dataBaseIri")?,
    )?;
    let report =
        shacler::validate(&data, shapes, &run_options(options)?).map_err(|f| failure(&f))?;
    let object = JSON::parse(&report.to_json())?;
    Reflect::set(&object, &"turtle".into(), &report.to_turtle().into())?;
    let written = if output_format(options)? == io::Format::Turtle {
        report.to_turtle()
    } else {
        let graph: Graph = report.triples().into_iter().collect();
        output(&graph, options, &REPORT_PREFIXES)?
    };
    Reflect::set(&object, &"output".into(), &written.into())?;
    Reflect::set(&object, &"text".into(), &report.to_text().into())?;
    Ok(object)
}

/// A compiled shapes graph. Compile once, then validate any number of data
/// graphs with [`Shapes::validate`].
#[wasm_bindgen]
pub struct Shapes {
    inner: shacler::Shapes,
}

#[wasm_bindgen]
impl Shapes {
    /// Parses and compiles a shapes graph. Throws a `ShaclParseError` if the
    /// text is not valid.
    #[wasm_bindgen(constructor)]
    pub fn new(
        text: &str,
        #[wasm_bindgen(unchecked_param_type = "ShapesOptions | null | undefined")] options: JsValue,
    ) -> Result<Shapes, JsValue> {
        let graph = parse(
            "shapes",
            text,
            string_option(&options, "format")?,
            string_option(&options, "baseIri")?,
        )?;
        Ok(Self {
            inner: shacler::Shapes::compile(&graph),
        })
    }

    /// The number of shapes found.
    #[wasm_bindgen(getter)]
    pub fn size(&self) -> usize {
        self.inner.len()
    }

    /// Shapes that cannot be used for validation, and why.
    #[wasm_bindgen(unchecked_return_type = "Diagnostic[]")]
    pub fn diagnostics(&self) -> Result<JsValue, JsValue> {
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
        JSON::parse(&format!("[{}]", items.join(",")))
    }

    /// Validates a data graph. Throws a `ShaclParseError` for invalid data
    /// and a `ShaclFailure` if validation cannot be carried out.
    #[wasm_bindgen(unchecked_return_type = "ValidationReport")]
    pub fn validate(
        &self,
        data: &str,
        #[wasm_bindgen(unchecked_param_type = "ValidateOptions | null | undefined")]
        options: JsValue,
    ) -> Result<JsValue, JsValue> {
        run(&self.inner, data, &options)
    }

    /// Executes the inference rules of the shapes graph on a data graph and
    /// returns the inferred triples. Throws a `ShaclParseError` for invalid
    /// data and a `ShaclFailure` if the rules cannot be executed.
    #[wasm_bindgen(unchecked_return_type = "Inferred")]
    pub fn infer(
        &self,
        data: &str,
        #[wasm_bindgen(unchecked_param_type = "InferOptions | null | undefined")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        run_infer(&self.inner, data, &options)
    }
}

/// Executes the inference rules of a shapes graph on a data graph, both
/// given as text, and returns the inferred triples.
#[wasm_bindgen(unchecked_return_type = "Inferred")]
pub fn infer(
    data: &str,
    shapes: &str,
    #[wasm_bindgen(unchecked_param_type = "InferTextOptions | null | undefined")] options: JsValue,
) -> Result<JsValue, JsValue> {
    let graph = parse(
        "shapes",
        shapes,
        string_option(&options, "shapesFormat")?,
        string_option(&options, "shapesBaseIri")?,
    )?;
    run_infer(&shacler::Shapes::compile(&graph), data, &options)
}

/// A SPARQL-RL rule set. Parse once, then evaluate it on any number of data
/// graphs with [`RuleSet::infer`].
#[wasm_bindgen]
pub struct RuleSet {
    inner: shacler::srl::RuleSet,
}

#[wasm_bindgen]
impl RuleSet {
    /// Parses a SPARQL-RL document and prepares it for evaluation. Throws a
    /// `ShaclParseError` for a syntax error, and a `ShaclFailure` if a rule
    /// is not well-formed, the rules cannot be stratified, or the document
    /// has `IMPORTS`.
    #[wasm_bindgen(constructor)]
    pub fn new(
        text: &str,
        #[wasm_bindgen(unchecked_param_type = "RuleSetOptions | null | undefined")]
        options: JsValue,
    ) -> Result<RuleSet, JsValue> {
        Ok(Self {
            inner: parse_rules(text, string_option(&options, "baseIri")?)?,
        })
    }

    /// The number of rules.
    #[wasm_bindgen(getter)]
    pub fn size(&self) -> usize {
        self.inner.len()
    }

    /// Evaluates the rule set on a data graph and returns the inferred
    /// triples. Throws a `ShaclParseError` for invalid data and a
    /// `ShaclFailure` if the rules cannot be evaluated.
    #[wasm_bindgen(unchecked_return_type = "Inferred")]
    pub fn infer(
        &self,
        data: &str,
        #[wasm_bindgen(unchecked_param_type = "RuleSetInferOptions | null | undefined")]
        options: JsValue,
    ) -> Result<JsValue, JsValue> {
        run_rules(&self.inner, data, &options)
    }
}

/// Evaluates a SPARQL-RL rule set on a data graph, both given as text, and
/// returns the inferred triples.
#[wasm_bindgen(js_name = inferRules, unchecked_return_type = "Inferred")]
pub fn infer_rules(
    data: &str,
    rules: &str,
    #[wasm_bindgen(unchecked_param_type = "RuleSetInferTextOptions | null | undefined")]
    options: JsValue,
) -> Result<JsValue, JsValue> {
    let rules = parse_rules(rules, string_option(&options, "rulesBaseIri")?)?;
    run_rules(&rules, data, &options)
}

/// Validates data against shapes, both given as text.
#[wasm_bindgen(unchecked_return_type = "ValidationReport")]
pub fn validate(
    data: &str,
    shapes: &str,
    #[wasm_bindgen(unchecked_param_type = "ValidateTextOptions | null | undefined")]
    options: JsValue,
) -> Result<JsValue, JsValue> {
    let graph = parse(
        "shapes",
        shapes,
        string_option(&options, "shapesFormat")?,
        string_option(&options, "shapesBaseIri")?,
    )?;
    run(&shacler::Shapes::compile(&graph), data, &options)
}

/// Parses a text in the given format and returns the number of triples.
/// Throws a `ShaclParseError` (with no `source`) if the text is not valid.
#[wasm_bindgen(js_name = checkSyntax, unchecked_return_type = "SyntaxCheck")]
pub fn check_syntax(
    text: &str,
    #[wasm_bindgen(unchecked_param_type = "Format | null | undefined")] format: Option<String>,
    #[wasm_bindgen(js_name = baseIri, unchecked_param_type = "string | null | undefined")]
    base_iri: Option<String>,
) -> Result<JsValue, JsValue> {
    let graph = io::parse(text, format_of(format.as_deref())?, base_iri.as_deref())
        .map_err(|problem| error("ShaclParseError", "parse", &problem.to_string()))?;
    let object = Object::new();
    Reflect::set(&object, &"triples".into(), &(graph.len() as f64).into())?;
    Ok(object.into())
}

/// The version of the engine.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}
