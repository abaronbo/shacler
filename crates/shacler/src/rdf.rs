//! RDF terms and the in-memory graph the engine works on.
//!
//! This is the only module that names `oxrdf` and `oxiri`. Everything else imports terms
//! and [`Graph`] from here, takes predicates as plain IRI strings, and never
//! sees oxrdf's borrowed `*Ref` types. That keeps the planned oxrdf 0.6
//! upgrade (which removes those types) local to this file. For the same
//! reason the adapter that lets SPARQL queries read a [`Graph`] lives here,
//! in [`query`].

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use oxrdf::{Dataset, GraphNameRef, NamedNodeRef, NamedOrBlankNodeRef, TermRef};

pub use oxrdf::{BaseDirection, BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Triple};

/// An immutable RDF graph with indexed lookups.
///
/// Cloning is cheap: the triples are shared.
#[derive(Clone, Default)]
pub struct Graph {
    ds: Arc<Dataset>,
}

impl fmt::Debug for Graph {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Graph({} triples)", self.len())
    }
}

impl FromIterator<Triple> for Graph {
    fn from_iter<I: IntoIterator<Item = Triple>>(iter: I) -> Self {
        let mut ds = Dataset::new();
        for triple in iter {
            ds.insert(triple.as_ref().in_graph(GraphNameRef::DefaultGraph));
        }
        Self { ds: Arc::new(ds) }
    }
}

/// A triple as a quad of the default graph, for the quad-based serialisers
/// of `io`.
pub(crate) fn in_default_graph(triple: &Triple) -> oxrdf::Quad {
    triple.as_ref().in_graph(GraphNameRef::DefaultGraph).into()
}

fn iri(p: &str) -> NamedNodeRef<'_> {
    NamedNodeRef::new_unchecked(p)
}

fn subject_ref(term: &Term) -> Option<NamedOrBlankNodeRef<'_>> {
    match term {
        Term::NamedNode(n) => Some(n.as_ref().into()),
        Term::BlankNode(b) => Some(b.as_ref().into()),
        _ => None,
    }
}

impl Graph {
    /// An empty graph.
    pub fn new() -> Self {
        Self::default()
    }

    fn view(&self) -> oxrdf::dataset::GraphView<'_> {
        self.ds.graph(GraphNameRef::DefaultGraph)
    }

    /// Number of triples.
    pub fn len(&self) -> usize {
        self.ds.len()
    }

    /// True if the graph has no triples.
    pub fn is_empty(&self) -> bool {
        self.ds.is_empty()
    }

    /// All triples, in index order.
    pub fn triples(&self) -> impl Iterator<Item = Triple> + '_ {
        self.view().iter().map(|t| t.into_owned())
    }

    /// True if the triple is in the graph.
    pub fn contains_triple(&self, triple: &Triple) -> bool {
        self.view().contains(triple)
    }

    /// Adds a triple; returns false if it was already there.
    ///
    /// A graph that shares its triples with a clone copies them first, so
    /// the clone stays as it was.
    pub(crate) fn insert(&mut self, triple: &Triple) -> bool {
        if self.contains_triple(triple) {
            return false;
        }
        Arc::make_mut(&mut self.ds).insert(triple.as_ref().in_graph(GraphNameRef::DefaultGraph))
    }

    /// Removes a triple; returns false if it was not there.
    pub(crate) fn remove(&mut self, triple: &Triple) -> bool {
        if !self.contains_triple(triple) {
            return false;
        }
        Arc::make_mut(&mut self.ds).remove(triple.as_ref().in_graph(GraphNameRef::DefaultGraph))
    }

    /// The objects of the triples `(subject, predicate, ?)`.
    ///
    /// Literals and triple terms are never subjects, so they yield nothing.
    pub fn objects(&self, subject: &Term, predicate: &str) -> Vec<Term> {
        let Some(s) = subject_ref(subject) else {
            return Vec::new();
        };
        self.view()
            .objects_for_subject_predicate(s, iri(predicate))
            .map(TermRef::into_owned)
            .collect()
    }

    /// One object of `(subject, predicate, ?)`, if any.
    pub fn object(&self, subject: &Term, predicate: &str) -> Option<Term> {
        let s = subject_ref(subject)?;
        self.view()
            .object_for_subject_predicate(s, iri(predicate))
            .map(TermRef::into_owned)
    }

    /// The subjects of the triples `(?, predicate, object)`.
    pub fn subjects(&self, predicate: &str, object: &Term) -> Vec<Term> {
        self.view()
            .subjects_for_predicate_object(iri(predicate), object.as_ref())
            .map(|s| Term::from(s.into_owned()))
            .collect()
    }

    /// True if the triple is in the graph.
    pub fn contains(&self, subject: &Term, predicate: &str, object: &Term) -> bool {
        let Some(s) = subject_ref(subject) else {
            return false;
        };
        self.view()
            .contains(oxrdf::TripleRef::new(s, iri(predicate), object.as_ref()))
    }

    /// The `(subject, object)` pairs of all triples with this predicate.
    pub fn with_predicate(&self, predicate: &str) -> Vec<(Term, Term)> {
        self.view()
            .triples_for_predicate(iri(predicate))
            .map(|t| (Term::from(t.subject.into_owned()), t.object.into_owned()))
            .collect()
    }

    /// The `(predicate, object)` pairs of all triples with this subject.
    pub fn outgoing(&self, subject: &Term) -> Vec<(NamedNode, Term)> {
        let Some(s) = subject_ref(subject) else {
            return Vec::new();
        };
        self.view()
            .triples_for_subject(s)
            .map(|t| (t.predicate.into_owned(), t.object.into_owned()))
            .collect()
    }

    /// The nodes of the graph: every distinct subject and object.
    pub fn nodes(&self) -> Vec<Term> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for t in self.view().iter() {
            let s = Term::from(t.subject.into_owned());
            if seen.insert(s.clone()) {
                out.push(s);
            }
            let o = t.object.into_owned();
            if seen.insert(o.clone()) {
                out.push(o);
            }
        }
        out
    }

    /// The reifiers of a triple: every `r` with `r rdf:reifies <<( s p o )>>`.
    pub fn reifiers(&self, subject: &Term, predicate: &NamedNode, object: &Term) -> Vec<Term> {
        let s = match subject {
            Term::NamedNode(n) => NamedOrBlankNode::NamedNode(n.clone()),
            Term::BlankNode(b) => NamedOrBlankNode::BlankNode(b.clone()),
            _ => return Vec::new(),
        };
        let triple = Term::Triple(Box::new(Triple::new(s, predicate.clone(), object.clone())));
        self.subjects(crate::vocab::rdf::REIFIES, &triple)
    }

    /// The `rdf:type` values of a node.
    pub fn types(&self, node: &Term) -> Vec<Term> {
        self.objects(node, crate::vocab::rdf::TYPE)
    }

    /// Reads a SHACL list starting at `head`.
    ///
    /// Returns `None` if `head` is not a well-formed SHACL list: each list
    /// node other than `rdf:nil` needs exactly one `rdf:first` and one
    /// `rdf:rest`, and the list must not loop.
    pub fn list(&self, head: &Term) -> Option<Vec<Term>> {
        use crate::vocab::rdf;
        let mut members = Vec::new();
        let mut seen = HashSet::new();
        let mut current = head.clone();
        loop {
            if is_iri(&current, rdf::NIL) {
                return Some(members);
            }
            if !seen.insert(current.clone()) {
                return None;
            }
            let mut first = self.objects(&current, rdf::FIRST);
            let mut rest = self.objects(&current, rdf::REST);
            if first.len() != 1 || rest.len() != 1 {
                return None;
            }
            members.push(first.pop()?);
            current = rest.pop()?;
        }
    }
}

/// True if `term` is the IRI `iri`.
pub fn is_iri(term: &Term, iri: &str) -> bool {
    matches!(term, Term::NamedNode(n) if n.as_str() == iri)
}

/// Builds an IRI term from a constant known to be a valid IRI.
pub fn named(iri: &str) -> NamedNode {
    NamedNode::new_unchecked(iri)
}

/// The IRI that relative IRI references of a document are resolved against.
#[derive(Clone, Debug)]
pub(crate) struct BaseIri(oxiri::Iri<String>);

impl BaseIri {
    /// A base IRI, which has to be absolute.
    pub fn new(iri: &str) -> Result<Self, String> {
        oxiri::Iri::parse(iri.to_owned())
            .map(Self)
            .map_err(|e| e.to_string())
    }

    /// The IRI that `reference` stands for.
    pub fn resolve(&self, reference: &str) -> Result<NamedNode, String> {
        self.0
            .resolve(reference)
            .map(|iri| NamedNode::new_unchecked(iri.into_inner()))
            .map_err(|e| e.to_string())
    }
}

/// An IRI term from text that has to be an absolute IRI.
pub(crate) fn absolute_iri(iri: &str) -> Result<NamedNode, String> {
    NamedNode::new(iri).map_err(|e| e.to_string())
}

/// A literal with a language tag and, if given, a base direction (`ltr` or
/// `rtl`).
pub(crate) fn language_literal(
    value: String,
    language: &str,
    direction: Option<&str>,
) -> Result<Literal, String> {
    let direction = match direction {
        None => {
            return Literal::new_language_tagged_literal(value, language)
                .map_err(|e| e.to_string());
        }
        Some("ltr") => BaseDirection::Ltr,
        Some("rtl") => BaseDirection::Rtl,
        Some(other) => {
            return Err(format!(
                "the base direction of a literal is ltr or rtl, not {other}"
            ));
        }
    };
    Literal::new_directional_language_tagged_literal(value, language, direction)
        .map_err(|e| e.to_string())
}

/// An insertion-ordered set of terms.
#[derive(Clone, Debug, Default)]
pub struct TermSet {
    items: Vec<Term>,
    index: HashSet<Term>,
}

impl TermSet {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a term; returns false if it was already present.
    pub fn insert(&mut self, term: Term) -> bool {
        if self.index.contains(&term) {
            return false;
        }
        self.index.insert(term.clone());
        self.items.push(term);
        true
    }

    /// True if the term is in the set.
    pub fn contains(&self, term: &Term) -> bool {
        self.index.contains(term)
    }

    /// Number of terms.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// True if the set is empty.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The terms in insertion order.
    pub fn iter(&self) -> std::slice::Iter<'_, Term> {
        self.items.iter()
    }

    /// The terms in insertion order.
    pub fn as_slice(&self) -> &[Term] {
        &self.items
    }
}

impl Extend<Term> for TermSet {
    fn extend<I: IntoIterator<Item = Term>>(&mut self, iter: I) {
        for term in iter {
            self.insert(term);
        }
    }
}

impl FromIterator<Term> for TermSet {
    fn from_iter<I: IntoIterator<Item = Term>>(iter: I) -> Self {
        let mut set = Self::new();
        set.extend(iter);
        set
    }
}

impl<'a> IntoIterator for &'a TermSet {
    type Item = &'a Term;
    type IntoIter = std::slice::Iter<'a, Term>;
    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

impl IntoIterator for TermSet {
    type Item = Term;
    type IntoIter = std::vec::IntoIter<Term>;
    fn into_iter(self) -> Self::IntoIter {
        self.items.into_iter()
    }
}

/// The view of a [`Graph`] that SPARQL queries run against.
///
/// SPARQL has no syntax for "this particular blank node", but SHACL has to
/// pre-bind blank focus nodes. So a blank node is written into a query as an
/// IRI in a reserved namespace ([`skolem_iri`]), and this view turns such an
/// IRI back into the blank node when the evaluator asks for the term. Inside
/// the evaluator the term is the blank node itself, so `isBlank`, `sameTerm`
/// and joins against the data behave as they should.
#[cfg(feature = "sparql")]
pub(crate) mod query {
    use std::convert::Infallible;
    use std::hash::{Hash, Hasher};

    use oxrdf::{
        BlankNode, Dataset, GraphNameRef, NamedNode, NamedOrBlankNode, NamedOrBlankNodeRef,
        QuadRef, Term, TermRef, Triple,
    };
    use spareval::{InternalQuad, QueryableDataset};

    use super::Graph;

    /// Namespace of the IRIs that stand for blank nodes inside a query.
    const SKOLEM: &str = "urn:x-shacler:bnode:";

    /// The IRI that stands for a blank node inside a query.
    pub(crate) fn skolem_iri(node: &BlankNode) -> NamedNode {
        NamedNode::new_unchecked(format!("{SKOLEM}{}", node.as_str()))
    }

    /// The blank node a reserved IRI stands for; any other IRI is itself.
    fn unskolemize_iri(iri: NamedNode) -> NamedOrBlankNode {
        match iri.as_str().strip_prefix(SKOLEM) {
            Some(id) => NamedOrBlankNode::BlankNode(BlankNode::new_unchecked(id)),
            None => NamedOrBlankNode::NamedNode(iri),
        }
    }

    /// Turns the reserved IRIs in a term back into blank nodes.
    fn unskolemize(term: Term) -> Term {
        match term {
            Term::NamedNode(iri) => unskolemize_iri(iri).into(),
            Term::Triple(triple) => {
                let Triple {
                    subject,
                    predicate,
                    object,
                } = *triple;
                let subject = match subject {
                    NamedOrBlankNode::NamedNode(iri) => unskolemize_iri(iri),
                    blank => blank,
                };
                Term::Triple(Box::new(Triple::new(
                    subject,
                    predicate,
                    unskolemize(object),
                )))
            }
            other => other,
        }
    }

    /// A term as the query evaluator holds it: borrowed from the graph where
    /// possible.
    #[derive(Clone)]
    pub(crate) enum QueryTerm<'a> {
        Owned(Term),
        Borrowed(TermRef<'a>),
    }

    impl QueryTerm<'_> {
        fn as_ref(&self) -> TermRef<'_> {
            match self {
                Self::Owned(term) => term.as_ref(),
                Self::Borrowed(term) => *term,
            }
        }
    }

    impl PartialEq for QueryTerm<'_> {
        fn eq(&self, other: &Self) -> bool {
            self.as_ref() == other.as_ref()
        }
    }

    impl Eq for QueryTerm<'_> {}

    impl Hash for QueryTerm<'_> {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.as_ref().hash(state);
        }
    }

    /// The name under which the rules of a shapes graph see the base graph:
    /// the data graph without the inferred triples.
    pub(crate) const BASE_GRAPH: &str = "urn:graph:base";

    /// A graph as a SPARQL dataset: its triples are the default graph. There
    /// is one named graph at most, [`BASE_GRAPH`], with the triples of
    /// another graph.
    #[derive(Clone, Copy)]
    pub(crate) struct QueryDataset<'a> {
        default: &'a Dataset,
        base: Option<&'a Dataset>,
    }

    impl Graph {
        /// The graph as a SPARQL dataset, with `base` as the named graph
        /// [`BASE_GRAPH`] if there is one.
        pub(crate) fn query_dataset<'a>(&'a self, base: Option<&'a Graph>) -> QueryDataset<'a> {
            QueryDataset {
                default: &self.ds,
                base: base.map(|graph| &*graph.ds),
            }
        }
    }

    type Quads<'a> = Box<dyn Iterator<Item = Result<InternalQuad<QueryTerm<'a>>, Infallible>> + 'a>;

    /// The triples of a graph that match a pattern, as quads of the graph
    /// `name`; `None` is the default graph.
    fn scan<'a>(
        dataset: &'a Dataset,
        subject: Option<&QueryTerm<'a>>,
        predicate: Option<&QueryTerm<'a>>,
        object: Option<&QueryTerm<'a>>,
        name: Option<QueryTerm<'a>>,
    ) -> Quads<'a> {
        let nothing = || -> Quads<'a> { Box::new(std::iter::empty()) };
        let internal = move |quad: QuadRef<'a>| {
            Ok(InternalQuad {
                subject: QueryTerm::Borrowed(quad.subject.into()),
                predicate: QueryTerm::Borrowed(quad.predicate.into()),
                object: QueryTerm::Borrowed(quad.object),
                graph_name: name.clone(),
            })
        };
        // A graph keeps its triples in the default graph of its dataset.
        let default = |quad: &QuadRef<'_>| quad.graph_name == GraphNameRef::DefaultGraph;
        // A predicate is always an IRI.
        let predicate = match predicate.map(QueryTerm::as_ref) {
            None => None,
            Some(TermRef::NamedNode(p)) => Some(p.into_owned()),
            Some(_) => return nothing(),
        };
        if let Some(subject) = subject {
            let subject = match subject.as_ref() {
                TermRef::NamedNode(s) => NamedOrBlankNodeRef::NamedNode(s),
                TermRef::BlankNode(s) => NamedOrBlankNodeRef::BlankNode(s),
                _ => return nothing(),
            };
            let object = object.cloned();
            Box::new(
                dataset
                    .quads_for_subject(subject)
                    .filter(move |quad| {
                        default(quad)
                            && predicate
                                .as_ref()
                                .is_none_or(|p| p.as_ref() == quad.predicate)
                            && object.as_ref().is_none_or(|o| o.as_ref() == quad.object)
                    })
                    .map(internal),
            )
        } else if let Some(object) = object {
            Box::new(
                dataset
                    .quads_for_object(object.as_ref())
                    .filter(move |quad| {
                        default(quad)
                            && predicate
                                .as_ref()
                                .is_none_or(|p| p.as_ref() == quad.predicate)
                    })
                    .map(internal),
            )
        } else if let Some(predicate) = predicate {
            Box::new(
                dataset
                    .quads_for_predicate(predicate.as_ref())
                    .filter(default)
                    .map(internal),
            )
        } else {
            Box::new(dataset.iter().filter(default).map(internal))
        }
    }

    impl<'a> QueryableDataset<'a> for QueryDataset<'a> {
        type InternalTerm = QueryTerm<'a>;
        type Error = Infallible;

        fn internal_quads_for_pattern(
            &self,
            subject: Option<&QueryTerm<'a>>,
            predicate: Option<&QueryTerm<'a>>,
            object: Option<&QueryTerm<'a>>,
            graph_name: Option<Option<&QueryTerm<'a>>>,
        ) -> impl Iterator<Item = Result<InternalQuad<QueryTerm<'a>>, Infallible>> + use<'a>
        {
            let base_name =
                || QueryTerm::Owned(Term::NamedNode(NamedNode::new_unchecked(BASE_GRAPH)));
            match (graph_name, self.base) {
                (Some(None), _) => scan(self.default, subject, predicate, object, None),
                // Any named graph, or the one named graph there is.
                (None, Some(base)) => scan(base, subject, predicate, object, Some(base_name())),
                (Some(Some(name)), Some(base)) if *name == base_name() => {
                    scan(base, subject, predicate, object, Some(base_name()))
                }
                _ => Box::new(std::iter::empty()),
            }
        }

        fn internalize_term(&self, term: Term) -> Result<QueryTerm<'a>, Infallible> {
            Ok(QueryTerm::Owned(unskolemize(term)))
        }

        fn externalize_term(&self, term: QueryTerm<'a>) -> Result<Term, Infallible> {
            Ok(match term {
                QueryTerm::Owned(term) => term,
                QueryTerm::Borrowed(term) => term.into_owned(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::parse_turtle;

    fn graph(body: &str) -> Graph {
        parse_turtle(&format!("@prefix ex: <http://ex/> .\n{body}"), None).unwrap()
    }

    fn ex(local: &str) -> Term {
        named(&format!("http://ex/{local}")).into()
    }

    #[test]
    fn reads_well_formed_lists() {
        let g = graph("ex:a ex:list ( 1 ex:b 'c' ) . ex:e ex:list () .");
        let head = g.object(&ex("a"), "http://ex/list").unwrap();
        let members = g.list(&head).unwrap();
        assert_eq!(members.len(), 3);
        assert_eq!(members[1], ex("b"));
        let empty = g.object(&ex("e"), "http://ex/list").unwrap();
        assert_eq!(g.list(&empty), Some(Vec::new()));
    }

    #[test]
    fn rejects_broken_lists() {
        let g = graph(
            "@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
             ex:noRest rdf:first 1 .
             ex:twoFirsts rdf:first 1, 2 ; rdf:rest rdf:nil .
             ex:loop rdf:first 1 ; rdf:rest ex:loop .
             ex:plain ex:p 1 .",
        );
        for node in ["noRest", "twoFirsts", "loop", "plain"] {
            assert_eq!(g.list(&ex(node)), None, "{node}");
        }
        assert_eq!(
            g.list(&Term::Literal(Literal::new_simple_literal("x"))),
            None
        );
    }

    #[test]
    fn finds_reifiers_written_as_annotations_or_triple_terms() {
        let g = graph(
            "@prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
             ex:a ex:p 1 {| ex:source ex:doc |} .
             ex:r rdf:reifies <<( ex:a ex:p 1 )>> .",
        );
        let one = Term::Literal(Literal::new_typed_literal(
            "1",
            named("http://www.w3.org/2001/XMLSchema#integer"),
        ));
        let reifiers = g.reifiers(&ex("a"), &named("http://ex/p"), &one);
        assert_eq!(reifiers.len(), 2);
        assert!(reifiers.contains(&ex("r")));
        assert!(g.reifiers(&ex("a"), &named("http://ex/q"), &one).is_empty());
    }

    #[test]
    fn lookups_ignore_terms_that_cannot_be_subjects() {
        let g = graph("ex:a ex:p 'x' .");
        let literal = Term::Literal(Literal::new_simple_literal("x"));
        assert!(g.objects(&literal, "http://ex/p").is_empty());
        assert!(g.outgoing(&literal).is_empty());
        assert_eq!(g.subjects("http://ex/p", &literal), vec![ex("a")]);
        assert_eq!(g.nodes().len(), 2);
    }
}
