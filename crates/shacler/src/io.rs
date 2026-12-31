//! Reading and writing graphs as text.

use std::fmt;
use std::str::FromStr;

use oxjsonld::{JsonLdParser, JsonLdSerializer};
use oxrdfxml::{RdfXmlParser, RdfXmlSerializer};
use oxttl::{
    NTriplesParser, NTriplesSerializer, TriGParser, TriGSerializer, TurtleParser, TurtleSerializer,
};

use crate::rdf::{Graph, Triple, in_default_graph};

/// A text syntax for RDF graphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// Turtle 1.2.
    Turtle,
    /// N-Triples 1.2.
    NTriples,
    /// TriG 1.2. Reading merges all graphs into one; writing gives the
    /// default graph only.
    TriG,
    /// JSON-LD 1.1. Remote contexts are never fetched.
    JsonLd,
    /// RDF/XML 1.1 (with RDF 1.2 extensions).
    RdfXml,
}

impl Format {
    /// Every format, in a fixed order.
    pub const ALL: [Format; 5] = [
        Format::Turtle,
        Format::NTriples,
        Format::TriG,
        Format::JsonLd,
        Format::RdfXml,
    ];

    /// The lowercase name used by the bindings and the command line:
    /// `turtle`, `ntriples`, `trig`, `jsonld` or `rdfxml`.
    pub fn name(self) -> &'static str {
        match self {
            Format::Turtle => "turtle",
            Format::NTriples => "ntriples",
            Format::TriG => "trig",
            Format::JsonLd => "jsonld",
            Format::RdfXml => "rdfxml",
        }
    }

    /// The format of a file extension without its dot, in any case: `ttl`,
    /// `nt`, `trig`, `jsonld` or `json`, `rdf`, `owl` or `xml`.
    pub fn from_extension(extension: &str) -> Option<Format> {
        match extension.to_ascii_lowercase().as_str() {
            "ttl" => Some(Format::Turtle),
            "nt" => Some(Format::NTriples),
            "trig" => Some(Format::TriG),
            "jsonld" | "json" => Some(Format::JsonLd),
            "rdf" | "owl" | "xml" => Some(Format::RdfXml),
            _ => None,
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Format {
    type Err = String;

    /// Accepts the names of [`Format::name`]. The error message lists them.
    fn from_str(name: &str) -> Result<Self, String> {
        Format::ALL
            .into_iter()
            .find(|format| format.name() == name)
            .ok_or_else(|| {
                format!("unknown format \"{name}\" (expected \"turtle\", \"ntriples\", \"trig\", \"jsonld\" or \"rdfxml\")")
            })
    }
}

/// A graph that cannot be written in the requested format.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct SerializeError(String);

/// A syntax error while parsing a graph.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ParseError(String);

/// Parses a Turtle 1.2 document.
///
/// `base_iri` resolves relative IRIs; a document that uses them without a
/// base is a syntax error.
pub fn parse_turtle(text: &str, base_iri: Option<&str>) -> Result<Graph, ParseError> {
    let mut parser = TurtleParser::new();
    if let Some(base) = base_iri {
        parser = parser
            .with_base_iri(base)
            .map_err(|e| ParseError(format!("invalid base IRI <{base}>: {e}")))?;
    }
    let triples: Result<Vec<Triple>, _> = parser.for_slice(text).collect();
    triples
        .map(Graph::from_iter)
        .map_err(|e| ParseError(e.to_string()))
}

/// Parses an N-Triples 1.2 document.
pub fn parse_ntriples(text: &str) -> Result<Graph, ParseError> {
    let triples: Result<Vec<Triple>, _> = NTriplesParser::new().for_slice(text).collect();
    triples
        .map(Graph::from_iter)
        .map_err(|e| ParseError(e.to_string()))
}

/// Parses a document in the given format into one graph.
///
/// `base_iri` resolves relative IRIs. For TriG, the default graph and all
/// named graphs are merged into the one result graph; graph names are dropped.
/// JSON-LD never fetches remote contexts: a document that needs one is a
/// syntax error, and only inline contexts work.
pub fn parse(text: &str, format: Format, base_iri: Option<&str>) -> Result<Graph, ParseError> {
    match format {
        Format::Turtle => parse_turtle(text, base_iri),
        Format::NTriples => parse_ntriples(text),
        Format::TriG => parse_trig(text, base_iri),
        Format::JsonLd => parse_jsonld(text, base_iri),
        Format::RdfXml => parse_rdfxml(text, base_iri),
    }
}

fn invalid_base(base: &str, error: impl fmt::Display) -> ParseError {
    ParseError(format!("invalid base IRI <{base}>: {error}"))
}

fn parse_trig(text: &str, base_iri: Option<&str>) -> Result<Graph, ParseError> {
    let mut parser = TriGParser::new();
    if let Some(base) = base_iri {
        parser = parser
            .with_base_iri(base)
            .map_err(|e| invalid_base(base, e))?;
    }
    let mut triples = Vec::new();
    for quad in parser.for_slice(text) {
        let quad = quad.map_err(|e| ParseError(e.to_string()))?;
        triples.push(Triple::new(quad.subject, quad.predicate, quad.object));
    }
    Ok(Graph::from_iter(triples))
}

fn parse_jsonld(text: &str, base_iri: Option<&str>) -> Result<Graph, ParseError> {
    // No load-document callback is set, so a remote @context is an error.
    let mut parser = JsonLdParser::new();
    if let Some(base) = base_iri {
        parser = parser
            .with_base_iri(base)
            .map_err(|e| invalid_base(base, e))?;
    }
    let mut triples = Vec::new();
    for quad in parser.for_slice(text) {
        let quad = quad.map_err(|e| ParseError(e.to_string()))?;
        triples.push(Triple::new(quad.subject, quad.predicate, quad.object));
    }
    Ok(Graph::from_iter(triples))
}

fn parse_rdfxml(text: &str, base_iri: Option<&str>) -> Result<Graph, ParseError> {
    let mut parser = RdfXmlParser::new();
    if let Some(base) = base_iri {
        parser = parser
            .with_base_iri(base)
            .map_err(|e| invalid_base(base, e))?;
    }
    let triples: Result<Vec<Triple>, _> = parser.for_slice(text).collect();
    triples
        .map(Graph::from_iter)
        .map_err(|e| ParseError(e.to_string()))
}

/// Serialises a graph in the given format, in a sorted order.
///
/// `prefixes` are `(prefix, namespace)` pairs, used by every format except
/// N-Triples. TriG writes everything in the default graph. RDF/XML and
/// JSON-LD cannot express every RDF 1.2 graph (for example a triple term as
/// an object); the error then says so, and nothing is written.
pub fn serialize(
    graph: &Graph,
    format: Format,
    prefixes: &[(&str, &str)],
) -> Result<String, SerializeError> {
    match format {
        Format::Turtle => Ok(to_turtle(graph, prefixes)),
        Format::NTriples => Ok(to_ntriples(graph)),
        Format::TriG => {
            let mut serializer = TriGSerializer::new();
            for (prefix, namespace) in prefixes {
                if let Ok(s) = serializer.clone().with_prefix(*prefix, *namespace) {
                    serializer = s;
                }
            }
            let mut writer = serializer.for_writer(Vec::new());
            for triple in sorted(graph) {
                writer
                    .serialize_quad(&in_default_graph(&triple))
                    .map_err(|e| failed(format, e))?;
            }
            finish(format, writer.finish())
        }
        Format::JsonLd => {
            let mut serializer = JsonLdSerializer::new();
            for (prefix, namespace) in prefixes {
                if let Ok(s) = serializer.clone().with_prefix(*prefix, *namespace) {
                    serializer = s;
                }
            }
            let mut writer = serializer.for_writer(Vec::new());
            for triple in sorted(graph) {
                writer
                    .serialize_quad(&in_default_graph(&triple))
                    .map_err(|e| failed(format, e))?;
            }
            finish(format, writer.finish())
        }
        Format::RdfXml => {
            let mut serializer = RdfXmlSerializer::new();
            for (prefix, namespace) in prefixes {
                if let Ok(s) = serializer.clone().with_prefix(*prefix, *namespace) {
                    serializer = s;
                }
            }
            let mut writer = serializer.for_writer(Vec::new());
            for triple in sorted(graph) {
                xml_writable(&triple)?;
                writer
                    .serialize_triple(&triple)
                    .map_err(|e| failed(format, e))?;
            }
            finish(format, writer.finish())
        }
    }
}

/// RDF/XML writes each predicate as an element name: a namespace plus a
/// local name, which must be a non-empty XML name. The writer does not check
/// this and would write a document that no parser reads, so check first,
/// also in the triple terms that are objects.
fn xml_writable(triple: &Triple) -> Result<(), SerializeError> {
    let predicate = triple.predicate.as_str();
    if xml_local_name(predicate).is_empty() {
        return Err(SerializeError(format!(
            "cannot write this graph as {}: the predicate <{predicate}> does not end in an XML name",
            Format::RdfXml
        )));
    }
    match &triple.object {
        crate::rdf::Term::Triple(inner) => xml_writable(inner),
        _ => Ok(()),
    }
}

/// The local name the RDF/XML writer splits off an IRI: the longest suffix
/// that is an XML name without `:` (the same rule as `oxrdfxml`).
fn xml_local_name(iri: &str) -> &str {
    let Some(base) = iri.rfind(|c| !is_xml_name_char(c) || c == ':') else {
        return "";
    };
    match iri[base..].find(|c| is_xml_name_start_char(c) && c != ':') {
        Some(start) => &iri[base + start..],
        None => "",
    }
}

/// `NameStartChar` of XML 1.0, fifth edition.
fn is_xml_name_start_char(c: char) -> bool {
    matches!(c,
        ':' | 'A'..='Z' | '_' | 'a'..='z'
        | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

/// `NameChar` of XML 1.0, fifth edition.
fn is_xml_name_char(c: char) -> bool {
    is_xml_name_start_char(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

fn sorted(graph: &Graph) -> Vec<Triple> {
    let mut triples: Vec<Triple> = graph.triples().collect();
    triples.sort_by_cached_key(|t| t.to_string());
    triples
}

fn failed(format: Format, error: std::io::Error) -> SerializeError {
    SerializeError(format!("cannot write this graph as {format}: {error}"))
}

fn finish(format: Format, bytes: std::io::Result<Vec<u8>>) -> Result<String, SerializeError> {
    let bytes = bytes.map_err(|e| failed(format, e))?;
    String::from_utf8(bytes).map_err(|e| SerializeError(e.to_string()))
}

/// Serialises a graph as Turtle, using the given `(prefix, namespace)` pairs.
///
/// Triples are written in a sorted order, so the same graph always gives the
/// same text.
pub fn to_turtle(graph: &Graph, prefixes: &[(&str, &str)]) -> String {
    let mut triples: Vec<Triple> = graph.triples().collect();
    triples.sort_by_cached_key(|t| t.to_string());
    triples_to_turtle(&triples, prefixes)
}

/// Serialises a graph as N-Triples, one line per triple, in a sorted order.
pub fn to_ntriples(graph: &Graph) -> String {
    let mut triples: Vec<Triple> = graph.triples().collect();
    triples.sort_by_cached_key(|t| t.to_string());
    let mut writer = NTriplesSerializer::new().for_writer(Vec::new());
    for triple in &triples {
        // Writing to a Vec cannot fail.
        let _ = writer.serialize_triple(triple);
    }
    String::from_utf8_lossy(&writer.finish()).into_owned()
}

/// Serialises triples as Turtle in the order given.
pub fn triples_to_turtle(triples: &[Triple], prefixes: &[(&str, &str)]) -> String {
    let mut serializer = TurtleSerializer::new();
    for (prefix, namespace) in prefixes {
        if let Ok(s) = serializer.clone().with_prefix(*prefix, *namespace) {
            serializer = s;
        }
    }
    let mut writer = serializer.for_writer(Vec::new());
    for triple in triples {
        // Writing to a Vec cannot fail.
        let _ = writer.serialize_triple(triple);
    }
    let bytes = writer.finish().unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURTLE: &str = r#"
        @prefix ex: <http://example.com/> .
        ex:a ex:name "Alice"@en ; ex:age 30 ; ex:knows ex:b , [ ex:name "anon" ] .
        ex:b ex:name "Bob" .
    "#;

    const PREFIXES: &[(&str, &str)] = &[("ex", "http://example.com/")];

    fn sample() -> Graph {
        parse_turtle(TURTLE, None).unwrap()
    }

    /// Triples without blank nodes, as sorted strings, so that graphs can be
    /// compared without isomorphism.
    fn ground(graph: &Graph) -> Vec<String> {
        let mut lines: Vec<String> = graph
            .triples()
            .map(|t| t.to_string())
            .filter(|t| !t.contains("_:"))
            .collect();
        lines.sort();
        lines
    }

    #[test]
    fn every_format_round_trips() {
        let graph = sample();
        for format in Format::ALL {
            let text = serialize(&graph, format, PREFIXES).unwrap();
            let back = parse(&text, format, None).unwrap();
            assert_eq!(back.len(), graph.len(), "{format}: {text}");
            assert_eq!(ground(&back), ground(&graph), "{format}");
        }
    }

    #[test]
    fn format_names_and_extensions() {
        for format in Format::ALL {
            assert_eq!(format.name().parse::<Format>().unwrap(), format);
        }
        let message = "rdf".parse::<Format>().unwrap_err();
        for name in ["turtle", "ntriples", "trig", "jsonld", "rdfxml"] {
            assert!(message.contains(name), "{message}");
        }
        assert_eq!(Format::from_extension("TTL"), Some(Format::Turtle));
        assert_eq!(Format::from_extension("nt"), Some(Format::NTriples));
        assert_eq!(Format::from_extension("trig"), Some(Format::TriG));
        assert_eq!(Format::from_extension("jsonld"), Some(Format::JsonLd));
        assert_eq!(Format::from_extension("json"), Some(Format::JsonLd));
        for extension in ["rdf", "owl", "xml"] {
            assert_eq!(Format::from_extension(extension), Some(Format::RdfXml));
        }
        assert_eq!(Format::from_extension("txt"), None);
    }

    #[test]
    fn trig_merges_all_graphs() {
        let text = r#"
            @prefix ex: <http://example.com/> .
            ex:a ex:p 1 .
            ex:g1 { ex:b ex:p 2 . }
            GRAPH ex:g2 { ex:c ex:p 3 . ex:a ex:p 1 . }
        "#;
        let graph = parse(text, Format::TriG, None).unwrap();
        assert_eq!(graph.len(), 3);
    }

    #[test]
    fn jsonld_reads_inline_contexts_and_a_base() {
        let text = r#"{"@context": {"name": "http://example.com/name"},
                        "@id": "a", "name": "Alice"}"#;
        let graph = parse(text, Format::JsonLd, Some("http://example.com/")).unwrap();
        assert_eq!(
            ground(&graph),
            ["<http://example.com/a> <http://example.com/name> \"Alice\""]
        );
    }

    #[test]
    fn jsonld_never_loads_remote_contexts() {
        let text = r#"{"@context": "http://example.invalid/context.jsonld",
                        "@id": "http://example.com/a", "name": "Alice"}"#;
        let error = parse(text, Format::JsonLd, None).unwrap_err().to_string();
        assert!(!error.is_empty());
        let text = r#"{"@context": ["http://example.invalid/context.jsonld"],
                        "@id": "http://example.com/a"}"#;
        assert!(parse(text, Format::JsonLd, None).is_err());
    }

    #[test]
    fn syntax_errors_and_bad_bases_are_errors() {
        for format in Format::ALL {
            assert!(parse("<<< not rdf", format, None).is_err(), "{format}");
        }
        for format in [Format::Turtle, Format::TriG, Format::JsonLd, Format::RdfXml] {
            let error = parse("", format, Some("not an iri")).unwrap_err();
            assert!(error.to_string().contains("invalid base IRI"), "{format}");
        }
    }

    #[test]
    fn relative_iris_use_the_base() {
        let rdfxml = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description rdf:about="a"><rdf:value>1</rdf:value></rdf:Description>
        </rdf:RDF>"#;
        let graph = parse(rdfxml, Format::RdfXml, Some("http://example.com/")).unwrap();
        assert!(ground(&graph)[0].starts_with("<http://example.com/a>"));
    }

    #[test]
    fn triple_terms_round_trip_where_the_format_can_hold_them() {
        let text = "@prefix ex: <http://example.com/> .\nex:a ex:said <<( ex:b ex:p ex:c )>> .";
        let graph = parse_turtle(text, None).unwrap();
        for format in [
            Format::Turtle,
            Format::NTriples,
            Format::TriG,
            Format::RdfXml,
        ] {
            let written = serialize(&graph, format, PREFIXES).unwrap();
            let back = parse(&written, format, None).unwrap();
            assert_eq!(ground(&back), ground(&graph), "{format}");
        }
        // The JSON-LD writer has no RDF 1.2 support: an error, not a panic.
        let error = serialize(&graph, Format::JsonLd, PREFIXES).unwrap_err();
        assert!(error.to_string().contains("jsonld"), "{error}");
    }

    #[test]
    fn rdfxml_refuses_predicates_without_an_xml_local_name() {
        for predicate in [
            "http://example.com/1",
            "urn:isbn:978",
            "http://example.com/",
        ] {
            let text = format!("<http://example.com/a> <{predicate}> <http://example.com/b> .");
            let graph = parse_ntriples(&text).unwrap();
            let error = serialize(&graph, Format::RdfXml, PREFIXES).unwrap_err();
            assert!(error.to_string().contains(predicate), "{error}");
        }
        // Also inside a triple term.
        let text = "<http://example.com/a> <http://example.com/said> <<( <http://example.com/b> <http://example.com/2> <http://example.com/c> )>> .";
        let graph = parse_ntriples(text).unwrap();
        assert!(serialize(&graph, Format::RdfXml, PREFIXES).is_err());
        // A predicate that does end in a name is written and reads back.
        let text = "<http://example.com/a> <http://example.com/p1> <http://example.com/b> .";
        let graph = parse_ntriples(text).unwrap();
        let written = serialize(&graph, Format::RdfXml, PREFIXES).unwrap();
        assert_eq!(
            ground(&parse(&written, Format::RdfXml, None).unwrap()),
            ground(&graph)
        );
    }
}
