//! `shacl-rs`: validate RDF data against SHACL 1.2 shapes from the command
//! line, or execute inference rules: those of a shapes graph, or a
//! SPARQL-RL rule set.
//!
//! Exit status of `validate`: 0 if the data conforms, 1 if it does not, 2 if
//! validation could not be carried out (unreadable input, or a SHACL
//! failure). Exit status of `infer`: 0 if the rules were executed, 2 if not.

use std::fmt::Write as _;
use std::path::{Path as FilePath, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use shacl_rs::message::{display_iri, display_term};
use shacl_rs::rdf::named;
use shacl_rs::srl::RuleSet;
use shacl_rs::vocab::sh;
use shacl_rs::{Graph, NamedNode, Options, Shapes, Term, ValidationReport, ValidationResult, io};

#[derive(Parser)]
#[command(name = "shacl-rs", version, about = "A SHACL 1.2 validator")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate a data graph against a shapes graph.
    ///
    /// Exits with 0 if the data conforms, 1 if it does not, and 2 if
    /// validation could not be carried out.
    Validate(ValidateArgs),
    /// Execute inference rules on a data graph and print the triples they
    /// infer.
    ///
    /// The rules are those of a shapes graph (--shapes, or the data file
    /// itself), or a SPARQL-RL rule set (--rules).
    ///
    /// Exits with 0 if the rules were executed and 2 if they could not be.
    Infer(InferArgs),
}

/// Settings that validation and inference share.
#[derive(clap::Args)]
struct EngineArgs {
    /// Also use rdfs:subClassOf triples from the shapes graph when deciding
    /// whether a node is an instance of a class.
    #[arg(long)]
    subclass_of_in_shapes_graph: bool,

    /// How deeply shapes may nest before the run is abandoned.
    #[arg(long, value_name = "N", default_value_t = Options::default().max_depth)]
    max_depth: usize,

    /// How often the rules of a layer may be executed while they still infer
    /// triples, before the run is abandoned.
    #[arg(long, value_name = "N", default_value_t = Options::default().max_rule_iterations)]
    max_rule_iterations: usize,

    /// How many triples rules may infer before the run is abandoned.
    #[arg(long, value_name = "N", default_value_t = Options::default().max_inferred_triples)]
    max_inferred_triples: usize,
}

impl EngineArgs {
    fn options(&self) -> Options {
        Options {
            subclass_of_in_shapes_graph: self.subclass_of_in_shapes_graph,
            max_depth: self.max_depth,
            max_rule_iterations: self.max_rule_iterations,
            max_inferred_triples: self.max_inferred_triples,
            ..Options::default()
        }
    }
}

#[derive(clap::Args)]
struct InferArgs {
    /// The data graph: a Turtle (.ttl) or N-Triples (.nt) file.
    #[arg(short, long, value_name = "FILE")]
    data: PathBuf,

    /// The shapes graph with the rules. Defaults to the data file, for files
    /// that hold both.
    #[arg(short, long, value_name = "FILE")]
    shapes: Option<PathBuf>,

    /// A SPARQL-RL rule set (a .srl file) to evaluate, instead of the rules
    /// of a shapes graph.
    #[arg(short, long, value_name = "FILE", conflicts_with_all = ["shapes", "rule_set"])]
    rules: Option<PathBuf>,

    /// A rule set (sh:RuleSet) whose rules are executed, with the rules of
    /// the rule sets it includes. Can be given several times. Without it,
    /// all rules of the shapes graph are executed.
    #[arg(long, value_name = "IRI")]
    rule_set: Vec<String>,

    /// How to print the triples.
    #[arg(short, long, value_enum, default_value_t = GraphFormat::Turtle)]
    format: GraphFormat,

    /// Print the data graph together with the inferred triples.
    #[arg(long)]
    with_data: bool,

    #[command(flatten)]
    engine: EngineArgs,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum GraphFormat {
    Turtle,
    Ntriples,
}

#[derive(clap::Args)]
struct ValidateArgs {
    /// The data graph: a Turtle (.ttl) or N-Triples (.nt) file.
    #[arg(short, long, value_name = "FILE")]
    data: PathBuf,

    /// The shapes graph. Defaults to the data file, for files that hold both.
    #[arg(short, long, value_name = "FILE")]
    shapes: Option<PathBuf>,

    /// How to print the validation report.
    #[arg(short, long, value_enum, default_value_t = Format::Text)]
    format: Format,

    /// Severities that should not make the data non-conforming. By default
    /// violations, warnings and infos all do. Results are still reported.
    #[arg(long, value_enum, value_name = "SEVERITY", num_args = 1..)]
    allow_severity: Vec<Severity>,

    /// Do not explain results with nested results (sh:detail).
    #[arg(long)]
    no_details: bool,

    /// Do not generate a message for results whose shape declares none.
    #[arg(long)]
    no_default_messages: bool,

    #[command(flatten)]
    engine: EngineArgs,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    /// A readable summary of each result.
    Text,
    /// The report as RDF in the SHACL validation report vocabulary.
    Turtle,
    /// The report as JSON.
    Json,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Severity {
    Violation,
    Warning,
    Info,
}

impl Severity {
    const ALL: [Self; 3] = [Self::Violation, Self::Warning, Self::Info];

    fn iri(self) -> NamedNode {
        named(match self {
            Self::Violation => sh::VIOLATION,
            Self::Warning => sh::WARNING,
            Self::Info => sh::INFO,
        })
    }
}

fn main() -> ExitCode {
    let Cli { command } = Cli::parse();
    let outcome = match command {
        Command::Validate(args) => validate(&args),
        Command::Infer(args) => infer(&args).map(|()| true),
    };
    match outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

/// Reads the data graph and compiles the shapes graph, which is the data
/// graph itself if no shapes file is given.
fn load(data: &FilePath, shapes: Option<&PathBuf>) -> Result<(Graph, Shapes), String> {
    let data = read_graph(data)?;
    let shapes_graph = match shapes {
        Some(path) => read_graph(path)?,
        None => data.clone(),
    };
    let shapes = Shapes::compile(&shapes_graph);
    for diagnostic in shapes.diagnostics() {
        let kind = if diagnostic.unsupported {
            "uses an unsupported feature"
        } else {
            "is ill-formed"
        };
        eprintln!(
            "warning: shape {} {kind}: {}",
            display_term(&diagnostic.shape),
            diagnostic.message
        );
    }
    Ok((data, shapes))
}

/// Executes the rules and prints the inferred triples.
fn infer(args: &InferArgs) -> Result<(), String> {
    // The prefixes of a SPARQL-RL document are used for the output.
    let mut prefixes: Vec<(String, String)> = Vec::new();
    let (data, inferred) = if let Some(path) = &args.rules {
        let data = read_graph(&args.data)?;
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let rules = RuleSet::parse(&text, base_iri(path).as_deref())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        prefixes = rules.prefixes().to_vec();
        let inferred = shacl_rs::srl::infer(&data, &rules, &args.engine.options())
            .map_err(|f| f.to_string())?;
        (data, inferred)
    } else {
        let (data, shapes) = load(&args.data, args.shapes.as_ref())?;
        let rule_sets = args
            .rule_set
            .iter()
            .map(|iri| NamedNode::new(iri).map_err(|e| format!("--rule-set {iri}: {e}")))
            .collect::<Result<Vec<_>, _>>()?;
        let inferred = shacl_rs::infer(&data, &shapes, &args.engine.options(), &rule_sets)
            .map_err(|f| f.to_string())?;
        (data, inferred)
    };
    let graph: Graph = if args.with_data {
        data.triples().chain(inferred.triples()).collect()
    } else {
        inferred
    };
    let prefixes: Vec<(&str, &str)> = prefixes
        .iter()
        .map(|(prefix, namespace)| (prefix.as_str(), namespace.as_str()))
        .collect();
    match args.format {
        GraphFormat::Turtle => print!("{}", io::to_turtle(&graph, &prefixes)),
        GraphFormat::Ntriples => print!("{}", io::to_ntriples(&graph)),
    }
    Ok(())
}

/// Runs the validation and prints the report. Returns whether the data conforms.
fn validate(args: &ValidateArgs) -> Result<bool, String> {
    let (data, shapes) = load(&args.data, args.shapes.as_ref())?;

    let conformance_disallows = (!args.allow_severity.is_empty()).then(|| {
        Severity::ALL
            .into_iter()
            .filter(|s| !args.allow_severity.contains(s))
            .map(Severity::iri)
            .collect()
    });
    let options = Options {
        conformance_disallows,
        default_messages: !args.no_default_messages,
        detail_depth: if args.no_details {
            0
        } else {
            Options::default().detail_depth
        },
        ..args.engine.options()
    };
    let report = shacl_rs::validate(&data, &shapes, &options).map_err(|f| f.to_string())?;
    match args.format {
        Format::Text => print!("{}", text_report(&report)),
        Format::Turtle => print!("{}", report.to_turtle()),
        Format::Json => println!("{}", report.to_json()),
    }
    Ok(report.conforms)
}

fn read_graph(path: &FilePath) -> Result<Graph, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let is_ntriples = path.extension().is_some_and(|e| e == "nt");
    let graph = if is_ntriples {
        io::parse_ntriples(&text)
    } else {
        io::parse_turtle(&text, base_iri(path).as_deref())
    };
    graph.map_err(|e| format!("{}: {e}", path.display()))
}

/// A `file:` IRI for the path, so relative IRIs in the file resolve.
fn base_iri(path: &FilePath) -> Option<String> {
    let absolute = std::fs::canonicalize(path).ok()?;
    let mut iri = String::from("file://");
    for segment in absolute.to_str()?.split('/').skip(1) {
        iri.push('/');
        for byte in segment.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&byte) {
                iri.push(byte as char);
            } else {
                let _ = write!(iri, "%{byte:02X}");
            }
        }
    }
    Some(iri)
}

fn text_report(report: &ValidationReport) -> String {
    let mut out = String::new();
    let count = report.results.len();
    let _ = writeln!(
        out,
        "Conforms: {} ({count} result{})",
        report.conforms,
        if count == 1 { "" } else { "s" }
    );
    for result in &report.results {
        out.push('\n');
        text_result(&mut out, result, 0);
    }
    out
}

/// One result, followed by the results that explain it, indented.
fn text_result(out: &mut String, result: &ValidationResult, level: usize) {
    let indent = "    ".repeat(level);
    let severity = display_iri(result.severity.as_str());
    let severity = severity.strip_prefix("sh:").unwrap_or(&severity);
    let _ = write!(
        out,
        "{indent}{severity} at {}",
        display_term(&result.focus_node)
    );
    if let Some(path) = &result.result_path {
        let _ = write!(out, ", path {path}");
    }
    out.push('\n');
    for message in &result.messages {
        let _ = writeln!(out, "{indent}  {}", message.value());
    }
    if let Some(value) = &result.value {
        let _ = writeln!(out, "{indent}  value:      {}", display_term(value));
    }
    let _ = writeln!(
        out,
        "{indent}  component:  {}",
        display_iri(result.source_constraint_component.as_str())
    );
    // A blank-node label says nothing about an inline constraint or shape.
    if let Some(constraint @ Term::NamedNode(_)) = &result.source_constraint {
        let _ = writeln!(out, "{indent}  constraint: {}", display_term(constraint));
    }
    if result.source_shape.is_named_node() {
        let _ = writeln!(
            out,
            "{indent}  shape:      {}",
            display_term(&result.source_shape)
        );
    }
    if !result.details.is_empty() {
        let _ = writeln!(out, "{indent}  because:");
        for detail in &result.details {
            text_result(out, detail, level + 1);
        }
    }
}
