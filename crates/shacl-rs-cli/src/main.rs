//! `shacl-rs`: validate RDF data against SHACL 1.2 shapes from the command line.
//!
//! Exit status: 0 if the data conforms, 1 if it does not, 2 if validation
//! could not be carried out (unreadable input, or a SHACL failure).

use std::fmt::Write as _;
use std::path::{Path as FilePath, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use shacl_rs::rdf::named;
use shacl_rs::vocab::{rdf, sh, xsd};
use shacl_rs::{Graph, NamedNode, Options, Shapes, Term, ValidationReport, io};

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

    /// Also use rdfs:subClassOf triples from the shapes graph when deciding
    /// whether a node is an instance of a class.
    #[arg(long)]
    subclass_of_in_shapes_graph: bool,

    /// How deeply shapes may nest before validation is abandoned.
    #[arg(long, value_name = "N", default_value_t = Options::default().max_depth)]
    max_depth: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    /// A readable summary of each result.
    Text,
    /// The report as RDF in the SHACL validation report vocabulary.
    Turtle,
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
    let Command::Validate(args) = command;
    match validate(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

/// Runs the validation and prints the report. Returns whether the data conforms.
fn validate(args: &ValidateArgs) -> Result<bool, String> {
    let data = read_graph(&args.data)?;
    let shapes_graph = match &args.shapes {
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
            show(&diagnostic.shape),
            diagnostic.message
        );
    }

    let conformance_disallows = (!args.allow_severity.is_empty()).then(|| {
        Severity::ALL
            .into_iter()
            .filter(|s| !args.allow_severity.contains(s))
            .map(Severity::iri)
            .collect()
    });
    let options = Options {
        conformance_disallows,
        subclass_of_in_shapes_graph: args.subclass_of_in_shapes_graph,
        max_depth: args.max_depth,
    };
    let report = shacl_rs::validate(&data, &shapes, &options).map_err(|f| f.to_string())?;
    match args.format {
        Format::Text => print!("{}", text_report(&report)),
        Format::Turtle => print!("{}", report.to_turtle()),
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

/// A term in N-Triples syntax, with well-known namespaces abbreviated.
fn show(term: &Term) -> String {
    match term {
        Term::NamedNode(n) => abbreviate(n.as_str()),
        other => other.to_string(),
    }
}

fn abbreviate(iri: &str) -> String {
    for (prefix, namespace) in [("sh", sh::NS), ("rdf", rdf::NS), ("xsd", xsd::NS)] {
        if let Some(local) = iri.strip_prefix(namespace) {
            return format!("{prefix}:{local}");
        }
    }
    format!("<{iri}>")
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
        let severity = abbreviate(result.severity.as_str());
        let severity = severity.strip_prefix("sh:").unwrap_or(&severity);
        let _ = writeln!(out, "\n{severity} at {}", show(&result.focus_node));
        if let Some(path) = &result.result_path {
            let _ = writeln!(out, "  path:      {path}");
        }
        if let Some(value) = &result.value {
            let _ = writeln!(out, "  value:     {}", show(value));
        }
        let _ = writeln!(
            out,
            "  component: {}",
            abbreviate(result.source_constraint_component.as_str())
        );
        let _ = writeln!(out, "  shape:     {}", show(&result.source_shape));
        for message in &result.messages {
            let _ = writeln!(out, "  message:   {}", message.value());
        }
    }
    out
}
