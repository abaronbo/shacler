//! SHACL property paths: parsing from a shapes graph, evaluation over a data
//! graph, and writing back as RDF for `sh:resultPath`.

use std::collections::HashSet;
use std::fmt;

use crate::rdf::{BlankNode, Graph, NamedNode, NamedOrBlankNode, Term, TermSet, Triple, named};
use crate::vocab::{rdf, sh};

/// A SHACL property path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Path {
    /// A single predicate.
    Predicate(NamedNode),
    /// `^path`
    Inverse(Box<Path>),
    /// `a / b / ...`, at least two members.
    Sequence(Vec<Path>),
    /// `a | b | ...`, at least two members.
    Alternative(Vec<Path>),
    /// `path*`
    ZeroOrMore(Box<Path>),
    /// `path+`
    OneOrMore(Box<Path>),
    /// `path?`
    ZeroOrOne(Box<Path>),
}

impl Path {
    /// Parses the path whose root is `node` in `graph`.
    ///
    /// Returns a description of the problem if the node is not a well-formed
    /// SHACL property path.
    pub fn parse(graph: &Graph, node: &Term) -> Result<Self, String> {
        Self::parse_inner(graph, node, &mut HashSet::new())
    }

    fn parse_inner(graph: &Graph, node: &Term, active: &mut HashSet<Term>) -> Result<Self, String> {
        match node {
            Term::NamedNode(n) => return Ok(Self::Predicate(n.clone())),
            Term::BlankNode(_) => {}
            other => return Err(format!("{other} is not a property path")),
        }
        if !active.insert(node.clone()) {
            return Err(format!("property path {node} refers to itself"));
        }
        let mut found: Vec<Self> = Vec::new();

        if !graph.objects(node, rdf::FIRST).is_empty() {
            let members = graph
                .list(node)
                .ok_or_else(|| format!("sequence path {node} is not a well-formed list"))?;
            if members.len() < 2 {
                return Err(format!("sequence path {node} needs at least two members"));
            }
            found.push(Self::Sequence(Self::parse_members(
                graph, &members, active,
            )?));
        }
        let alternatives = graph.objects(node, sh::ALTERNATIVE_PATH);
        if !alternatives.is_empty() {
            let [list] = alternatives.as_slice() else {
                return Err(format!("{node} has more than one sh:alternativePath"));
            };
            let members = graph
                .list(list)
                .ok_or_else(|| format!("sh:alternativePath of {node} is not a well-formed list"))?;
            if members.len() < 2 {
                return Err(format!(
                    "alternative path {node} needs at least two members"
                ));
            }
            found.push(Self::Alternative(Self::parse_members(
                graph, &members, active,
            )?));
        }
        type Wrap = fn(Box<Path>) -> Path;
        let unary: [(&str, Wrap); 4] = [
            (sh::INVERSE_PATH, Path::Inverse),
            (sh::ZERO_OR_MORE_PATH, Path::ZeroOrMore),
            (sh::ONE_OR_MORE_PATH, Path::OneOrMore),
            (sh::ZERO_OR_ONE_PATH, Path::ZeroOrOne),
        ];
        for (predicate, wrap) in unary {
            let values = graph.objects(node, predicate);
            if values.is_empty() {
                continue;
            }
            let [inner] = values.as_slice() else {
                return Err(format!("{node} has more than one value for <{predicate}>"));
            };
            found.push(wrap(Box::new(Self::parse_inner(graph, inner, active)?)));
        }
        active.remove(node);

        let mut found = found.into_iter();
        match (found.next(), found.next()) {
            (Some(path), None) => Ok(path),
            (None, _) => Err(format!("{node} is not a property path")),
            (Some(_), Some(_)) => Err(format!(
                "{node} matches more than one kind of property path"
            )),
        }
    }

    fn parse_members(
        graph: &Graph,
        members: &[Term],
        active: &mut HashSet<Term>,
    ) -> Result<Vec<Self>, String> {
        members
            .iter()
            .map(|m| Self::parse_inner(graph, m, active))
            .collect()
    }

    /// The predicate, if this is a predicate path.
    pub fn as_predicate(&self) -> Option<&NamedNode> {
        match self {
            Self::Predicate(p) => Some(p),
            _ => None,
        }
    }

    /// The nodes reachable from `start` along this path.
    pub fn eval(&self, graph: &Graph, start: &Term) -> TermSet {
        let mut from = TermSet::new();
        from.insert(start.clone());
        self.step(graph, &from, true)
    }

    /// The nodes from which `end` is reachable along this path.
    pub fn eval_inverse(&self, graph: &Graph, end: &Term) -> TermSet {
        let mut from = TermSet::new();
        from.insert(end.clone());
        self.step(graph, &from, false)
    }

    /// Follows the path from every node in `from`, forwards or backwards.
    fn step(&self, graph: &Graph, from: &TermSet, forward: bool) -> TermSet {
        match self {
            Self::Predicate(p) => {
                let mut out = TermSet::new();
                for node in from {
                    if forward {
                        out.extend(graph.objects(node, p.as_str()));
                    } else {
                        out.extend(graph.subjects(p.as_str(), node));
                    }
                }
                out
            }
            Self::Inverse(inner) => inner.step(graph, from, !forward),
            Self::Sequence(parts) => {
                let mut current = from.clone();
                // Walking a sequence backwards means taking its steps in
                // reverse order, each one backwards.
                let ordered: Box<dyn Iterator<Item = &Self>> = if forward {
                    Box::new(parts.iter())
                } else {
                    Box::new(parts.iter().rev())
                };
                for part in ordered {
                    current = part.step(graph, &current, forward);
                    if current.is_empty() {
                        break;
                    }
                }
                current
            }
            Self::Alternative(parts) => {
                let mut out = TermSet::new();
                for part in parts {
                    out.extend(part.step(graph, from, forward).iter().cloned());
                }
                out
            }
            Self::ZeroOrMore(inner) => Self::closure(inner, graph, from.clone(), forward),
            Self::OneOrMore(inner) => {
                let first = inner.step(graph, from, forward);
                Self::closure(inner, graph, first, forward)
            }
            Self::ZeroOrOne(inner) => {
                let mut out = from.clone();
                out.extend(inner.step(graph, from, forward).iter().cloned());
                out
            }
        }
    }

    /// Everything reachable from `seed` by zero or more applications of `inner`.
    fn closure(inner: &Self, graph: &Graph, seed: TermSet, forward: bool) -> TermSet {
        let mut reached = seed.clone();
        let mut frontier = seed;
        while !frontier.is_empty() {
            let mut next = TermSet::new();
            for node in &inner.step(graph, &frontier, forward) {
                if reached.insert(node.clone()) {
                    next.insert(node.clone());
                }
            }
            frontier = next;
        }
        reached
    }

    /// Writes the path as RDF and returns its root node.
    ///
    /// Blank nodes are fresh, so the result is a deep copy of the path as it
    /// appeared in the shapes graph.
    pub fn write_rdf(
        &self,
        triples: &mut Vec<Triple>,
        fresh: &mut dyn FnMut() -> BlankNode,
    ) -> Term {
        match self {
            Self::Predicate(p) => Term::NamedNode(p.clone()),
            Self::Sequence(parts) => Self::write_list(parts, triples, fresh),
            Self::Alternative(parts) => {
                let list = Self::write_list(parts, triples, fresh);
                let node = fresh();
                triples.push(Triple::new(node.clone(), named(sh::ALTERNATIVE_PATH), list));
                Term::BlankNode(node)
            }
            Self::Inverse(inner) => Self::write_unary(sh::INVERSE_PATH, inner, triples, fresh),
            Self::ZeroOrMore(inner) => {
                Self::write_unary(sh::ZERO_OR_MORE_PATH, inner, triples, fresh)
            }
            Self::OneOrMore(inner) => {
                Self::write_unary(sh::ONE_OR_MORE_PATH, inner, triples, fresh)
            }
            Self::ZeroOrOne(inner) => {
                Self::write_unary(sh::ZERO_OR_ONE_PATH, inner, triples, fresh)
            }
        }
    }

    fn write_unary(
        predicate: &str,
        inner: &Self,
        triples: &mut Vec<Triple>,
        fresh: &mut dyn FnMut() -> BlankNode,
    ) -> Term {
        let value = inner.write_rdf(triples, fresh);
        let node = fresh();
        triples.push(Triple::new(node.clone(), named(predicate), value));
        Term::BlankNode(node)
    }

    fn write_list(
        parts: &[Self],
        triples: &mut Vec<Triple>,
        fresh: &mut dyn FnMut() -> BlankNode,
    ) -> Term {
        let mut rest = Term::NamedNode(named(rdf::NIL));
        for part in parts.iter().rev() {
            let value = part.write_rdf(triples, fresh);
            let node = fresh();
            triples.push(Triple::new(
                NamedOrBlankNode::BlankNode(node.clone()),
                named(rdf::FIRST),
                value,
            ));
            triples.push(Triple::new(
                NamedOrBlankNode::BlankNode(node.clone()),
                named(rdf::REST),
                rest,
            ));
            rest = Term::BlankNode(node);
        }
        rest
    }
}

/// SPARQL property path syntax.
impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn join(f: &mut fmt::Formatter<'_>, parts: &[Path], sep: &str) -> fmt::Result {
            f.write_str("(")?;
            for (i, part) in parts.iter().enumerate() {
                if i > 0 {
                    f.write_str(sep)?;
                }
                write!(f, "{part}")?;
            }
            f.write_str(")")
        }
        match self {
            Self::Predicate(p) => write!(f, "{p}"),
            Self::Inverse(inner) => write!(f, "^{inner}"),
            Self::Sequence(parts) => join(f, parts, "/"),
            Self::Alternative(parts) => join(f, parts, "|"),
            Self::ZeroOrMore(inner) => write!(f, "({inner})*"),
            Self::OneOrMore(inner) => write!(f, "({inner})+"),
            Self::ZeroOrOne(inner) => write!(f, "({inner})?"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::parse_turtle;

    const PREFIXES: &str =
        "@prefix ex: <http://ex/> . @prefix sh: <http://www.w3.org/ns/shacl#> .\n";

    fn graph(body: &str) -> Graph {
        parse_turtle(&format!("{PREFIXES}{body}"), None).unwrap()
    }

    fn ex(local: &str) -> Term {
        Term::NamedNode(named(&format!("http://ex/{local}")))
    }

    fn path_of(g: &Graph, shape: &str) -> Path {
        let node = g.object(&ex(shape), sh::PATH).unwrap();
        Path::parse(g, &node).unwrap()
    }

    fn names(set: &TermSet) -> Vec<String> {
        let mut v: Vec<String> = set
            .iter()
            .map(|t| t.to_string().replace("<http://ex/", "").replace('>', ""))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn sequence_forwards_and_backwards() {
        let g = graph(
            "ex:a ex:p ex:b . ex:b ex:q ex:c . ex:x ex:p ex:y . ex:y ex:q ex:c .
             ex:S sh:path ( ex:p ex:q ) . ex:I sh:path [ sh:inversePath ( ex:p ex:q ) ] .",
        );
        assert_eq!(names(&path_of(&g, "S").eval(&g, &ex("a"))), ["c"]);
        // Inverse of a sequence: q backwards first, then p backwards.
        assert_eq!(names(&path_of(&g, "I").eval(&g, &ex("c"))), ["a", "x"]);
        assert_eq!(
            names(&path_of(&g, "S").eval_inverse(&g, &ex("c"))),
            ["a", "x"]
        );
    }

    #[test]
    fn repetition_handles_cycles_and_zero_length() {
        let g = graph(
            "ex:a ex:p ex:b . ex:b ex:p ex:c . ex:c ex:p ex:a .
             ex:Star sh:path [ sh:zeroOrMorePath ex:p ] .
             ex:Plus sh:path [ sh:oneOrMorePath ex:p ] .
             ex:Opt sh:path [ sh:zeroOrOnePath ex:p ] .",
        );
        assert_eq!(
            names(&path_of(&g, "Star").eval(&g, &ex("a"))),
            ["a", "b", "c"]
        );
        assert_eq!(
            names(&path_of(&g, "Plus").eval(&g, &ex("a"))),
            ["a", "b", "c"]
        );
        assert_eq!(names(&path_of(&g, "Opt").eval(&g, &ex("a"))), ["a", "b"]);
        // A node that is not in the graph still reaches itself with zero steps.
        assert_eq!(names(&path_of(&g, "Star").eval(&g, &ex("zz"))), ["zz"]);
        assert!(path_of(&g, "Plus").eval(&g, &ex("zz")).is_empty());
    }

    #[test]
    fn nested_and_double_inverse() {
        let g = graph(
            "ex:a ex:p ex:b . ex:a ex:q ex:c . ex:c ex:p ex:d .
             ex:Alt sh:path [ sh:alternativePath ( ex:p ( ex:q ex:p ) ) ] .
             ex:Twice sh:path [ sh:inversePath [ sh:inversePath ex:p ] ] .",
        );
        assert_eq!(names(&path_of(&g, "Alt").eval(&g, &ex("a"))), ["b", "d"]);
        assert_eq!(names(&path_of(&g, "Twice").eval(&g, &ex("a"))), ["b"]);
    }

    #[test]
    fn rejects_malformed_paths() {
        let g = graph(
            "ex:One sh:path ( ex:p ) .
             ex:Two sh:path [ sh:inversePath ex:p ; sh:zeroOrMorePath ex:p ] .
             ex:Lit sh:path \"p\" .
             ex:Loop sh:path _:l . _:l sh:inversePath _:l .",
        );
        for shape in ["One", "Two", "Lit", "Loop"] {
            let node = g.object(&ex(shape), sh::PATH).unwrap();
            assert!(
                Path::parse(&g, &node).is_err(),
                "{shape} should be rejected"
            );
        }
    }

    #[test]
    fn round_trips_through_rdf() {
        let g = graph(
            "ex:S sh:path ( ex:p [ sh:alternativePath ( ex:q [ sh:inversePath ex:r ] ) ] [ sh:zeroOrMorePath ex:s ] ) .",
        );
        let path = path_of(&g, "S");
        let mut triples = Vec::new();
        let mut n = 0;
        let root = path.write_rdf(&mut triples, &mut || {
            n += 1;
            BlankNode::new_unchecked(format!("p{n}"))
        });
        let copy = Graph::from_iter(triples);
        assert_eq!(Path::parse(&copy, &root).unwrap(), path);
    }
}
