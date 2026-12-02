//! Reading and writing graphs as text.

use oxttl::{NTriplesParser, NTriplesSerializer, TurtleParser, TurtleSerializer};

use crate::rdf::{Graph, Triple};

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
