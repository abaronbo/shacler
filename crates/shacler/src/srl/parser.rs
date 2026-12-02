//! The SPARQL-RL grammar: a document as text becomes a [`Document`].
//!
//! The parser is a recursive descent over the tokens of [`super::lexer`],
//! one function per production or group of productions. The three areas of
//! the grammar that write triples (data blocks, head templates and body
//! patterns) share their functions and differ by [`Mode`]: only templates
//! and patterns have variables, only patterns have paths.

use std::collections::HashMap;

use super::ast::{
    Aggregate, AggregateName, Binary, BuiltIn, Document, Element, Expr, Node, Rule, TripleNode,
    Unary,
};
use super::lexer::{self, Spanned, Token};
use crate::rdf::{BaseIri, Literal, NamedNode, absolute_iri, language_literal, named};
use crate::vocab::{rdf, xsd};

/// A syntax error and where it is, as an index into the characters of the
/// document.
#[derive(Clone, Debug)]
pub(super) struct SyntaxError {
    pub message: String,
    pub at: usize,
}

type Parsed<T> = Result<T, SyntaxError>;

/// Parses a document. `base_iri` resolves relative IRI references until the
/// document declares a base itself.
pub(super) fn parse(chars: &[char], base_iri: Option<&str>) -> Parsed<Document> {
    let tokens = lexer::tokens(chars).map_err(|e| SyntaxError {
        message: e.message,
        at: e.at,
    })?;
    let base = match base_iri {
        Some(iri) => Some(BaseIri::new(iri).map_err(|e| SyntaxError {
            message: format!("the base IRI <{iri}> is not an absolute IRI: {e}"),
            at: 0,
        })?),
        None => None,
    };
    let mut parser = Parser {
        tokens,
        at: 0,
        chars,
        base,
        prefixes: Vec::new(),
        document: Document::default(),
        data_blanks: Blanks::default(),
    };
    parser.document()?;
    parser.document.prefixes = parser.prefixes;
    Ok(parser.document)
}

/// Which of the three areas that write triples is being parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Data,
    Template,
    Pattern,
}

/// Which rule elements a sequence may have besides triple patterns and
/// filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sequence {
    /// A rule body: also negations, assignments and groups.
    Body,
    /// The body of a negation.
    Negation,
    /// A group pattern: also assignments.
    Group,
}

/// The blank nodes of one data graph, head or body.
#[derive(Default)]
struct Blanks {
    labels: HashMap<String, usize>,
    next: usize,
}

impl Blanks {
    fn fresh(&mut self) -> Node {
        self.next += 1;
        Node::Blank(self.next - 1)
    }

    fn labelled(&mut self, label: &str) -> Node {
        if let Some(&id) = self.labels.get(label) {
            return Node::Blank(id);
        }
        let Node::Blank(id) = self.fresh() else {
            unreachable!("fresh() returns a blank node")
        };
        self.labels.insert(label.to_owned(), id);
        Node::Blank(id)
    }
}

/// The predicate of a property list: an IRI or a variable, or in a pattern
/// a path of several steps.
enum Verb {
    Simple(Node),
    /// The steps of a path; the flag is set for an inverse step.
    Path(Vec<(NamedNode, bool)>),
}

struct Parser<'a> {
    tokens: Vec<Spanned>,
    at: usize,
    chars: &'a [char],
    base: Option<BaseIri>,
    /// (prefix, namespace) pairs; a prefix that is declared again is replaced.
    prefixes: Vec<(String, String)>,
    document: Document,
    data_blanks: Blanks,
}

/// What a token looks like in a message.
fn describe(token: &Token) -> String {
    match token {
        Token::Iri(iri) => format!("<{iri}>"),
        Token::PrefixedName { prefix, local } => format!("{prefix}:{local}"),
        Token::BlankLabel(label) => format!("_:{label}"),
        Token::Var(name) => format!("?{name}"),
        Token::LangDir { language, .. } => format!("@{language}"),
        Token::Integer(text) | Token::Decimal(text) | Token::Double(text) => text.clone(),
        Token::String { .. } => "a string".to_owned(),
        Token::Word(word) => word.clone(),
        Token::Symbol(symbol) => format!("'{symbol}'"),
        Token::End => "the end of the document".to_owned(),
    }
}

fn iri_node(iri: &str) -> Node {
    Node::Iri(named(iri))
}

impl Parser<'_> {
    // Tokens.

    fn peek(&self) -> &Token {
        &self.tokens[self.at].token
    }

    fn peek_at(&self, offset: usize) -> &Token {
        let index = (self.at + offset).min(self.tokens.len() - 1);
        &self.tokens[index].token
    }

    fn advance(&mut self) -> Token {
        let token = self.tokens[self.at].token.clone();
        if self.at + 1 < self.tokens.len() {
            self.at += 1;
        }
        token
    }

    fn error_at<T>(&self, index: usize, message: impl Into<String>) -> Parsed<T> {
        Err(SyntaxError {
            message: message.into(),
            at: self.tokens[index.min(self.tokens.len() - 1)].start,
        })
    }

    fn error<T>(&self, message: impl Into<String>) -> Parsed<T> {
        self.error_at(self.at, message)
    }

    /// "expected X, found Y" at the current token.
    fn expected<T>(&self, what: &str) -> Parsed<T> {
        self.error(format!("expected {what}, found {}", describe(self.peek())))
    }

    fn is_symbol(&self, symbol: &str) -> bool {
        matches!(self.peek(), Token::Symbol(s) if *s == symbol)
    }

    fn eat_symbol(&mut self, symbol: &str) -> bool {
        let found = self.is_symbol(symbol);
        if found {
            self.advance();
        }
        found
    }

    fn expect_symbol(&mut self, symbol: &str) -> Parsed<()> {
        if self.eat_symbol(symbol) {
            Ok(())
        } else {
            self.expected(&format!("'{symbol}'"))
        }
    }

    /// True if the current token is this keyword, in any case.
    fn is_keyword(&self, keyword: &str) -> bool {
        matches!(self.peek(), Token::Word(word) if word.eq_ignore_ascii_case(keyword))
    }

    fn eat_keyword(&mut self, keyword: &str) -> bool {
        let found = self.is_keyword(keyword);
        if found {
            self.advance();
        }
        found
    }

    fn expect_keyword(&mut self, keyword: &str) -> Parsed<()> {
        if self.eat_keyword(keyword) {
            Ok(())
        } else {
            self.expected(keyword)
        }
    }

    /// The line of the current token, counted from 1.
    fn line(&self) -> usize {
        let start = self.tokens[self.at].start;
        1 + self.chars[..start].iter().filter(|c| **c == '\n').count()
    }

    // The document: declarations, rules and data blocks in any order.

    fn document(&mut self) -> Parsed<()> {
        loop {
            if self.eat_keyword("BASE") {
                let Token::Iri(reference) = self.peek().clone() else {
                    return self.expected("an IRI in angle brackets after BASE");
                };
                let iri = self.resolve(&reference)?;
                self.advance();
                self.base = Some(BaseIri::new(iri.as_str()).or_else(|e| self.error(e))?);
            } else if self.eat_keyword("PREFIX") {
                let prefix = match self.peek() {
                    Token::PrefixedName { prefix, local } if local.is_empty() => prefix.clone(),
                    _ => return self.expected("a prefix ending in ':' after PREFIX"),
                };
                self.advance();
                let Token::Iri(reference) = self.peek().clone() else {
                    return self.expected("an IRI in angle brackets as the namespace");
                };
                let namespace = self.resolve(&reference)?;
                self.advance();
                self.prefixes.retain(|(declared, _)| *declared != prefix);
                self.prefixes.push((prefix, namespace.into_string()));
            } else if self.eat_keyword("VERSION") {
                match self.peek() {
                    Token::String { long: false, .. } => {
                        self.advance();
                    }
                    _ => return self.expected("a version label in quotes after VERSION"),
                }
            } else if self.eat_keyword("IMPORTS") {
                let iri = self.iri()?;
                self.document.imports.push(iri);
            } else if self.is_keyword("RULE") {
                let rule = self.rule()?;
                self.document.rules.push(rule);
            } else if self.eat_keyword("DATA") {
                self.expect_symbol("{")?;
                let mut blanks = std::mem::take(&mut self.data_blanks);
                let mut triples = Vec::new();
                let block = self.triples_block(Mode::Data, &mut blanks, &mut triples);
                self.data_blanks = blanks;
                block?;
                self.expect_symbol("}")?;
                self.document.data.extend(triples);
            } else if *self.peek() == Token::End {
                return Ok(());
            } else {
                return self.expected("RULE, DATA, PREFIX, BASE, VERSION or IMPORTS");
            }
        }
    }

    fn rule(&mut self) -> Parsed<Rule> {
        let line = self.line();
        self.expect_keyword("RULE")?;
        let name = match self.peek() {
            Token::Iri(_) | Token::PrefixedName { .. } => Some(self.iri()?),
            _ => None,
        };
        self.expect_symbol("{")?;
        let mut head = Vec::new();
        self.triples_block(Mode::Template, &mut Blanks::default(), &mut head)?;
        self.expect_symbol("}")?;
        self.expect_keyword("WHERE")?;
        let ground = self.eat_keyword("GROUND");
        self.expect_symbol("{")?;
        let body = self.elements(Sequence::Body, &mut Blanks::default())?;
        self.expect_symbol("}")?;
        Ok(Rule {
            name,
            line,
            head,
            body,
            ground,
        })
    }

    // Rule elements.

    /// A sequence of rule elements, up to the closing brace.
    fn elements(&mut self, sequence: Sequence, blanks: &mut Blanks) -> Parsed<Vec<Element>> {
        let mut elements = Vec::new();
        self.triple_patterns(blanks, &mut elements)?;
        loop {
            if self.eat_keyword("FILTER") {
                elements.push(Element::Filter(self.constraint()?));
            } else if sequence == Sequence::Body && self.eat_keyword("NOT") {
                let ground = self.eat_keyword("GROUND");
                self.expect_symbol("{")?;
                let inner = self.elements(Sequence::Negation, blanks)?;
                self.expect_symbol("}")?;
                elements.push(Element::Not { ground, inner });
            } else if sequence != Sequence::Negation && self.eat_keyword("SET") {
                self.expect_symbol("(")?;
                let variable = self.variable()?;
                self.expect_symbol(":=")?;
                let expression = self.expression()?;
                self.expect_symbol(")")?;
                elements.push(Element::Set {
                    variable,
                    expression,
                });
            } else if sequence == Sequence::Body && self.eat_keyword("GROUP") {
                elements.push(self.group(blanks)?);
            } else if self.is_symbol("}") {
                return Ok(elements);
            } else {
                let allowed = match sequence {
                    Sequence::Body => "a triple pattern, FILTER, NOT, SET, GROUP or '}'",
                    Sequence::Negation => "a triple pattern, FILTER or '}'",
                    Sequence::Group => "a triple pattern, FILTER, SET or '}'",
                };
                return self.expected(allowed);
            }
            self.eat_symbol(".");
            self.triple_patterns(blanks, &mut elements)?;
        }
    }

    /// A block of triple patterns, if one starts here.
    fn triple_patterns(&mut self, blanks: &mut Blanks, elements: &mut Vec<Element>) -> Parsed<()> {
        let mut triples = Vec::new();
        self.triples_block(Mode::Pattern, blanks, &mut triples)?;
        elements.extend(triples.into_iter().map(Element::Triple));
        Ok(())
    }

    /// What follows the keyword `GROUP`.
    fn group(&mut self, blanks: &mut Blanks) -> Parsed<Element> {
        let mut keys = Vec::new();
        if self.eat_keyword("BY") {
            keys.push(self.variable()?);
            while matches!(self.peek(), Token::Var(_)) {
                let key = self.variable()?;
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        self.expect_symbol("{")?;
        // A group pattern only sees the group keys, so a blank node label in
        // it is not the one of the same name outside.
        let outer = std::mem::take(&mut blanks.labels);
        let pattern = self.elements(Sequence::Group, blanks);
        blanks.labels = outer;
        let pattern = pattern?;
        self.expect_symbol("}")?;
        self.expect_symbol("[")?;
        let mut aggregates = Vec::new();
        if !self.is_symbol("]") {
            loop {
                let variable = self.variable()?;
                self.expect_symbol(":=")?;
                aggregates.push((variable, self.aggregate()?));
                if !self.eat_symbol(",") {
                    break;
                }
            }
        }
        self.expect_symbol("]")?;
        Ok(Element::Group {
            keys,
            pattern,
            aggregates,
        })
    }

    fn aggregate(&mut self) -> Parsed<Aggregate> {
        let name = match self.peek() {
            Token::Word(word) => match word.to_ascii_uppercase().as_str() {
                "COUNT" => Some(AggregateName::Count),
                "MIN" => Some(AggregateName::Min),
                "MAX" => Some(AggregateName::Max),
                "SUM" => Some(AggregateName::Sum),
                _ => None,
            },
            _ => None,
        };
        let Some(name) = name else {
            return self.expected("one of the aggregation functions COUNT, MIN, MAX and SUM");
        };
        self.advance();
        self.expect_symbol("(")?;
        let distinct = name == AggregateName::Count && self.eat_keyword("DISTINCT");
        let argument = if name == AggregateName::Count && self.eat_symbol("*") {
            None
        } else if matches!(self.peek(), Token::Var(_)) {
            Some(self.variable()?)
        } else if name == AggregateName::Count {
            return self.expected("a variable or '*'");
        } else {
            return self.expected("a variable");
        };
        self.expect_symbol(")")?;
        Ok(Aggregate {
            name,
            argument,
            distinct,
        })
    }

    fn variable(&mut self) -> Parsed<String> {
        match self.peek() {
            Token::Var(name) => {
                let name = name.clone();
                self.advance();
                Ok(name)
            }
            _ => self.expected("a variable"),
        }
    }

    // Triples: data, templates and patterns.

    /// True if a subject can start at the current token.
    fn starts_subject(&self, mode: Mode) -> bool {
        match self.peek() {
            Token::Iri(_)
            | Token::PrefixedName { .. }
            | Token::BlankLabel(_)
            | Token::Integer(_)
            | Token::Decimal(_)
            | Token::Double(_)
            | Token::String { .. } => true,
            // In a data block a variable is an error, reported as such.
            Token::Var(_) => true,
            Token::Word(word) => {
                word.eq_ignore_ascii_case("true") || word.eq_ignore_ascii_case("false") || {
                    // `a` is a predicate; as a subject it is an error of
                    // its own, not the end of the block.
                    word == "a" && mode != Mode::Pattern
                }
            }
            Token::Symbol(symbol) => matches!(*symbol, "[" | "(" | "<<" | "<<("),
            _ => false,
        }
    }

    /// `TriplesSameSubject ( '.' TriplesBlock? )?`, if one starts here.
    fn triples_block(
        &mut self,
        mode: Mode,
        blanks: &mut Blanks,
        out: &mut Vec<TripleNode>,
    ) -> Parsed<()> {
        while self.starts_subject(mode) {
            self.triples_same_subject(mode, blanks, out)?;
            if !self.eat_symbol(".") {
                break;
            }
        }
        Ok(())
    }

    fn triples_same_subject(
        &mut self,
        mode: Mode,
        blanks: &mut Blanks,
        out: &mut Vec<TripleNode>,
    ) -> Parsed<()> {
        // A blank node property list, a collection or a reified triple can
        // stand alone; any other subject needs a property list.
        let empty_brackets = (self.is_symbol("[") && *self.peek_at(1) == Token::Symbol("]"))
            || (self.is_symbol("(") && *self.peek_at(1) == Token::Symbol(")"));
        let stands_alone =
            !empty_brackets && (self.is_symbol("[") || self.is_symbol("(") || self.is_symbol("<<"));
        let subject = self.graph_node(mode, blanks, out)?;
        if stands_alone && !self.starts_verb(mode) {
            return Ok(());
        }
        self.property_list(&subject, mode, blanks, out)
    }

    /// True if a verb can start at the current token.
    fn starts_verb(&self, mode: Mode) -> bool {
        match self.peek() {
            Token::Iri(_) | Token::PrefixedName { .. } => true,
            Token::Word(word) => word == "a",
            Token::Var(_) => mode != Mode::Data,
            Token::Symbol(symbol) => mode == Mode::Pattern && matches!(*symbol, "^" | "("),
            _ => false,
        }
    }

    /// `Verb ObjectList ( ';' ( Verb ObjectList )? )*`
    fn property_list(
        &mut self,
        subject: &Node,
        mode: Mode,
        blanks: &mut Blanks,
        out: &mut Vec<TripleNode>,
    ) -> Parsed<()> {
        loop {
            let verb_at = self.at;
            let verb = self.verb(mode)?;
            loop {
                self.object(subject, &verb, verb_at, mode, blanks, out)?;
                if !self.eat_symbol(",") {
                    break;
                }
            }
            let mut more = false;
            while self.eat_symbol(";") {
                more = self.starts_verb(mode);
                if more {
                    break;
                }
            }
            if !more {
                return Ok(());
            }
        }
    }

    /// The predicate of a property list.
    fn verb(&mut self, mode: Mode) -> Parsed<Verb> {
        if let Token::Var(name) = self.peek() {
            if mode == Mode::Data {
                return self.error("a DATA block cannot have variables");
            }
            let name = name.clone();
            self.advance();
            return Ok(Verb::Simple(Node::Var(name)));
        }
        if mode != Mode::Pattern {
            return match self.peek() {
                Token::Iri(_) | Token::PrefixedName { .. } => {
                    Ok(Verb::Simple(Node::Iri(self.iri()?)))
                }
                Token::Word(word) if word == "a" => {
                    self.advance();
                    Ok(Verb::Simple(iri_node(rdf::TYPE)))
                }
                _ => self.expected("a predicate: an IRI or 'a'"),
            };
        }
        let mut steps = Vec::new();
        self.path(false, &mut steps)?;
        Ok(match steps.as_slice() {
            [(predicate, false)] => Verb::Simple(Node::Iri(predicate.clone())),
            _ => Verb::Path(steps),
        })
    }

    /// `PathEltOrInverse ( '/' PathEltOrInverse )*`, as steps in the order
    /// they are walked. With `inverse`, the path is walked backwards.
    fn path(&mut self, inverse: bool, steps: &mut Vec<(NamedNode, bool)>) -> Parsed<()> {
        let mut sequence = Vec::new();
        loop {
            let mut element = Vec::new();
            let inverted = self.eat_symbol("^");
            if self.eat_symbol("(") {
                self.path(inverted, &mut element)?;
                self.expect_symbol(")")?;
            } else {
                let predicate = match self.peek() {
                    Token::Iri(_) | Token::PrefixedName { .. } => self.iri()?,
                    Token::Word(word) if word == "a" => {
                        self.advance();
                        named(rdf::TYPE)
                    }
                    _ => return self.expected("a predicate: an IRI, 'a' or a path"),
                };
                element.push((predicate, inverted));
            }
            sequence.push(element);
            if !self.eat_symbol("/") {
                break;
            }
        }
        if inverse {
            sequence.reverse();
            for element in &mut sequence {
                element.reverse();
                for step in element.iter_mut() {
                    step.1 = !step.1;
                }
            }
        }
        steps.extend(sequence.into_iter().flatten());
        Ok(())
    }

    /// `GraphNode Annotation`: one object of a property list, with the
    /// triples it stands for.
    fn object(
        &mut self,
        subject: &Node,
        verb: &Verb,
        verb_at: usize,
        mode: Mode,
        blanks: &mut Blanks,
        out: &mut Vec<TripleNode>,
    ) -> Parsed<()> {
        let object = self.graph_node(mode, blanks, out)?;
        let triple = match verb {
            Verb::Simple(predicate) => {
                let triple = TripleNode {
                    subject: subject.clone(),
                    predicate: predicate.clone(),
                    object,
                };
                out.push(triple.clone());
                Some(triple)
            }
            Verb::Path(steps) => {
                // A path is a chain of triple patterns through nodes that
                // have no name.
                let mut from = subject.clone();
                for (index, (predicate, inverse)) in steps.iter().enumerate() {
                    let to = if index + 1 == steps.len() {
                        object.clone()
                    } else {
                        blanks.fresh()
                    };
                    let (s, o) = if *inverse {
                        (to.clone(), from)
                    } else {
                        (from, to.clone())
                    };
                    out.push(TripleNode {
                        subject: s,
                        predicate: Node::Iri(predicate.clone()),
                        object: o,
                    });
                    from = to;
                }
                None
            }
        };
        // Annotation: reifiers and annotation blocks, in any number.
        let mut reifier: Option<Node> = None;
        loop {
            let annotation_block = self.is_symbol("{|");
            if !annotation_block && !self.is_symbol("~") {
                return Ok(());
            }
            let Some(triple) = &triple else {
                return self.error_at(
                    verb_at,
                    "a triple written with a path cannot have a reifier or an annotation",
                );
            };
            if annotation_block {
                self.advance();
                let reifier = match reifier.take() {
                    Some(reifier) => reifier,
                    None => {
                        let reifier = blanks.fresh();
                        out.push(reifies(&reifier, triple));
                        reifier
                    }
                };
                self.property_list(&reifier, mode, blanks, out)?;
                self.expect_symbol("|}")?;
            } else {
                let id = self.reifier(mode, blanks)?;
                out.push(reifies(&id, triple));
                reifier = Some(id);
            }
        }
    }

    /// `'~' ReifierId?`: the reifier, which is a new blank node if no
    /// identifier follows.
    fn reifier(&mut self, mode: Mode, blanks: &mut Blanks) -> Parsed<Node> {
        self.expect_symbol("~")?;
        match self.peek() {
            Token::Var(name) => {
                if mode == Mode::Data {
                    return self.error("a DATA block cannot have variables");
                }
                let name = name.clone();
                self.advance();
                Ok(Node::Var(name))
            }
            Token::Iri(_) | Token::PrefixedName { .. } => Ok(Node::Iri(self.iri()?)),
            Token::BlankLabel(label) => {
                let label = label.clone();
                self.advance();
                Ok(blanks.labelled(&label))
            }
            Token::Symbol("[") if *self.peek_at(1) == Token::Symbol("]") => {
                self.advance();
                self.advance();
                Ok(blanks.fresh())
            }
            _ => Ok(blanks.fresh()),
        }
    }

    /// A subject or object: a term, a blank node property list, a
    /// collection or a reified triple. The triples that the last three
    /// stand for go to `out`.
    fn graph_node(
        &mut self,
        mode: Mode,
        blanks: &mut Blanks,
        out: &mut Vec<TripleNode>,
    ) -> Parsed<Node> {
        if self.is_symbol("[") {
            self.advance();
            let node = blanks.fresh();
            if self.eat_symbol("]") {
                return Ok(node);
            }
            self.property_list(&node, mode, blanks, out)?;
            self.expect_symbol("]")?;
            return Ok(node);
        }
        if self.is_symbol("(") {
            self.advance();
            let mut members = Vec::new();
            while !self.eat_symbol(")") {
                members.push(self.graph_node(mode, blanks, out)?);
            }
            // The list, last node first.
            let mut rest = iri_node(rdf::NIL);
            for member in members.into_iter().rev() {
                let node = blanks.fresh();
                out.push(TripleNode {
                    subject: node.clone(),
                    predicate: iri_node(rdf::FIRST),
                    object: member,
                });
                out.push(TripleNode {
                    subject: node.clone(),
                    predicate: iri_node(rdf::REST),
                    object: rest,
                });
                rest = node;
            }
            return Ok(rest);
        }
        if self.is_symbol("<<") {
            return self.reified_triple(mode, blanks, out);
        }
        self.term(mode, blanks)
    }

    /// `'<<' subject verb object Reifier? '>>'`: the reifier of the triple.
    fn reified_triple(
        &mut self,
        mode: Mode,
        blanks: &mut Blanks,
        out: &mut Vec<TripleNode>,
    ) -> Parsed<Node> {
        self.expect_symbol("<<")?;
        let subject = self.reified_position(mode, blanks, out)?;
        let predicate = self.simple_verb(mode)?;
        let object = self.reified_position(mode, blanks, out)?;
        let reifier = if self.is_symbol("~") {
            self.reifier(mode, blanks)?
        } else {
            blanks.fresh()
        };
        self.expect_symbol(">>")?;
        out.push(reifies(
            &reifier,
            &TripleNode {
                subject,
                predicate,
                object,
            },
        ));
        Ok(reifier)
    }

    /// The subject or object of a reified triple: a term or another reified
    /// triple, but no collection and no property list.
    fn reified_position(
        &mut self,
        mode: Mode,
        blanks: &mut Blanks,
        out: &mut Vec<TripleNode>,
    ) -> Parsed<Node> {
        if self.is_symbol("<<") {
            return self.reified_triple(mode, blanks, out);
        }
        if self.is_symbol("(") {
            return self.expected("a term or a reified triple");
        }
        self.term(mode, blanks)
    }

    /// The predicate inside a reified triple or a triple term: an IRI, `a`
    /// or, outside data blocks, a variable.
    fn simple_verb(&mut self, mode: Mode) -> Parsed<Node> {
        match self.peek() {
            Token::Var(name) => {
                if mode == Mode::Data {
                    return self.error("a DATA block cannot have variables");
                }
                let name = name.clone();
                self.advance();
                Ok(Node::Var(name))
            }
            Token::Iri(_) | Token::PrefixedName { .. } => Ok(Node::Iri(self.iri()?)),
            Token::Word(word) if word == "a" => {
                self.advance();
                Ok(iri_node(rdf::TYPE))
            }
            _ => self.expected("a predicate: an IRI or 'a'"),
        }
    }

    /// `'<<(' subject verb object ')>>'`
    fn triple_term(&mut self, mode: Mode, blanks: &mut Blanks) -> Parsed<Node> {
        self.expect_symbol("<<(")?;
        let subject = self.triple_term_position(mode, blanks)?;
        let predicate = self.simple_verb(mode)?;
        let object = self.triple_term_position(mode, blanks)?;
        self.expect_symbol(")>>")?;
        Ok(Node::Triple(Box::new(TripleNode {
            subject,
            predicate,
            object,
        })))
    }

    /// The subject or object of a triple term: a term, but not the empty
    /// list.
    fn triple_term_position(&mut self, mode: Mode, blanks: &mut Blanks) -> Parsed<Node> {
        if self.is_symbol("(") || self.is_symbol("[") && *self.peek_at(1) != Token::Symbol("]") {
            return self.expected("a term");
        }
        self.term(mode, blanks)
    }

    /// A variable, an IRI, a literal, a blank node, `()` or a triple term.
    fn term(&mut self, mode: Mode, blanks: &mut Blanks) -> Parsed<Node> {
        match self.peek().clone() {
            Token::Var(name) => {
                if mode == Mode::Data {
                    return self.error("a DATA block cannot have variables");
                }
                self.advance();
                Ok(Node::Var(name))
            }
            Token::Iri(_) | Token::PrefixedName { .. } => Ok(Node::Iri(self.iri()?)),
            Token::BlankLabel(label) => {
                self.advance();
                Ok(blanks.labelled(&label))
            }
            Token::Symbol("[") if *self.peek_at(1) == Token::Symbol("]") => {
                self.advance();
                self.advance();
                Ok(blanks.fresh())
            }
            Token::Symbol("(") if *self.peek_at(1) == Token::Symbol(")") => {
                self.advance();
                self.advance();
                Ok(iri_node(rdf::NIL))
            }
            Token::Symbol("<<(") => self.triple_term(mode, blanks),
            _ => match self.literal()? {
                Some(literal) => Ok(Node::Literal(literal)),
                None => self.expected("a term"),
            },
        }
    }

    /// A literal, if one starts here.
    fn literal(&mut self) -> Parsed<Option<Literal>> {
        let literal = match self.peek().clone() {
            Token::Integer(text) => Literal::new_typed_literal(text, named(xsd::INTEGER)),
            Token::Decimal(text) => Literal::new_typed_literal(text, named(xsd::DECIMAL)),
            Token::Double(text) => Literal::new_typed_literal(text, named(xsd::DOUBLE)),
            Token::Word(word) if word.eq_ignore_ascii_case("true") => {
                Literal::new_typed_literal("true", named(xsd::BOOLEAN))
            }
            Token::Word(word) if word.eq_ignore_ascii_case("false") => {
                Literal::new_typed_literal("false", named(xsd::BOOLEAN))
            }
            Token::String { value, .. } => {
                self.advance();
                if let Token::LangDir {
                    language,
                    direction,
                } = self.peek().clone()
                {
                    let literal = language_literal(value, &language, direction.as_deref())
                        .or_else(|e| self.error(e))?;
                    self.advance();
                    return Ok(Some(literal));
                }
                if self.eat_symbol("^^") {
                    let datatype = self.iri()?;
                    return Ok(Some(Literal::new_typed_literal(value, datatype)));
                }
                return Ok(Some(Literal::new_simple_literal(value)));
            }
            _ => return Ok(None),
        };
        self.advance();
        Ok(Some(literal))
    }

    // IRIs.

    /// The IRI a reference in angle brackets stands for.
    fn resolve(&self, reference: &str) -> Parsed<NamedNode> {
        let resolved = match &self.base {
            Some(base) => base.resolve(reference),
            None => absolute_iri(reference).map_err(|e| {
                format!("{e}; a relative IRI reference needs a base IRI, which BASE declares")
            }),
        };
        resolved.or_else(|e| self.error(format!("<{reference}> is not an IRI: {e}")))
    }

    /// `IRIREF | PrefixedName`
    fn iri(&mut self) -> Parsed<NamedNode> {
        let iri = match self.peek() {
            Token::Iri(reference) => self.resolve(reference)?,
            Token::PrefixedName { prefix, local } => {
                let Some((_, namespace)) = self.prefixes.iter().find(|(p, _)| p == prefix) else {
                    return self.error(format!("the prefix {prefix}: is not declared"));
                };
                let iri = format!("{namespace}{local}");
                absolute_iri(&iri)
                    .or_else(|e| self.error(format!("{prefix}:{local} is not an IRI: {e}")))?
            }
            _ => return self.expected("an IRI"),
        };
        self.advance();
        Ok(iri)
    }

    // Expressions.

    /// What follows `FILTER`: an expression in brackets, a built-in call or
    /// a function call.
    fn constraint(&mut self) -> Parsed<Expr> {
        match self.peek() {
            Token::Symbol("(") => {
                self.advance();
                let expression = self.expression()?;
                self.expect_symbol(")")?;
                Ok(expression)
            }
            Token::Word(_) => self.built_in_call(),
            Token::Iri(_) | Token::PrefixedName { .. } => {
                let function = self.iri()?;
                if !self.is_symbol("(") {
                    return self.expected("the arguments of the function, in brackets");
                }
                Ok(Expr::Function(function, self.arguments()?))
            }
            _ => self.expected("an expression in brackets or a function call after FILTER"),
        }
    }

    fn expression(&mut self) -> Parsed<Expr> {
        let mut left = self.and_expression()?;
        while self.eat_symbol("||") {
            let right = self.and_expression()?;
            left = binary(Binary::Or, left, right);
        }
        Ok(left)
    }

    fn and_expression(&mut self) -> Parsed<Expr> {
        let mut left = self.relational_expression()?;
        while self.eat_symbol("&&") {
            let right = self.relational_expression()?;
            left = binary(Binary::And, left, right);
        }
        Ok(left)
    }

    fn relational_expression(&mut self) -> Parsed<Expr> {
        let left = self.additive_expression()?;
        let operator = match self.peek() {
            Token::Symbol("=") => Binary::Equal,
            Token::Symbol("!=") => Binary::NotEqual,
            Token::Symbol("<") => Binary::Less,
            Token::Symbol(">") => Binary::Greater,
            Token::Symbol("<=") => Binary::LessOrEqual,
            Token::Symbol(">=") => Binary::GreaterOrEqual,
            Token::Word(word) if word.eq_ignore_ascii_case("IN") => {
                self.advance();
                return Ok(Expr::In(false, Box::new(left), self.arguments()?));
            }
            Token::Word(word) if word.eq_ignore_ascii_case("NOT") => {
                self.advance();
                self.expect_keyword("IN")?;
                return Ok(Expr::In(true, Box::new(left), self.arguments()?));
            }
            _ => return Ok(left),
        };
        self.advance();
        let right = self.additive_expression()?;
        Ok(binary(operator, left, right))
    }

    fn additive_expression(&mut self) -> Parsed<Expr> {
        let mut left = self.multiplicative_expression()?;
        loop {
            if self.eat_symbol("+") {
                let right = self.multiplicative_expression()?;
                left = binary(Binary::Add, left, right);
            } else if self.eat_symbol("-") {
                let right = self.multiplicative_expression()?;
                left = binary(Binary::Subtract, left, right);
            } else if matches!(self.peek(), Token::Integer(text) | Token::Decimal(text) | Token::Double(text) if text.starts_with(['+', '-']))
            {
                // `?x +1`: a signed number after an operand is an addition.
                let Some(literal) = self.literal()? else {
                    return self.expected("a number");
                };
                let mut right = Expr::Literal(literal);
                loop {
                    let operator = if self.eat_symbol("*") {
                        Binary::Multiply
                    } else if self.eat_symbol("/") {
                        Binary::Divide
                    } else {
                        break;
                    };
                    right = binary(operator, right, self.unary_expression()?);
                }
                left = binary(Binary::Add, left, right);
            } else {
                return Ok(left);
            }
        }
    }

    fn multiplicative_expression(&mut self) -> Parsed<Expr> {
        let mut left = self.unary_expression()?;
        loop {
            let operator = if self.eat_symbol("*") {
                Binary::Multiply
            } else if self.eat_symbol("/") {
                Binary::Divide
            } else {
                return Ok(left);
            };
            left = binary(operator, left, self.unary_expression()?);
        }
    }

    fn unary_expression(&mut self) -> Parsed<Expr> {
        let operator = if self.eat_symbol("!") {
            Unary::Not
        } else if self.eat_symbol("+") {
            Unary::Plus
        } else if self.eat_symbol("-") {
            Unary::Minus
        } else {
            return self.primary_expression();
        };
        Ok(Expr::Unary(operator, Box::new(self.primary_expression()?)))
    }

    fn primary_expression(&mut self) -> Parsed<Expr> {
        match self.peek().clone() {
            Token::Symbol("(") => {
                self.advance();
                let expression = self.expression()?;
                self.expect_symbol(")")?;
                Ok(expression)
            }
            Token::Var(name) => {
                self.advance();
                Ok(Expr::Var(name))
            }
            Token::Iri(_) | Token::PrefixedName { .. } => {
                let iri = self.iri()?;
                if self.is_symbol("(") {
                    Ok(Expr::Function(iri, self.arguments()?))
                } else {
                    Ok(Expr::Iri(iri))
                }
            }
            Token::Symbol("<<(") => self.expression_triple_term(),
            Token::Word(word)
                if !word.eq_ignore_ascii_case("true") && !word.eq_ignore_ascii_case("false") =>
            {
                self.built_in_call()
            }
            _ => match self.literal()? {
                Some(literal) => Ok(Expr::Literal(literal)),
                None => self.expected("an expression"),
            },
        }
    }

    /// `'<<(' subject verb object ')>>'` in an expression, as a call of
    /// `TRIPLE`.
    fn expression_triple_term(&mut self) -> Parsed<Expr> {
        self.expect_symbol("<<(")?;
        let subject = self.expression_triple_position(false)?;
        let predicate = match self.simple_verb(Mode::Pattern)? {
            Node::Var(name) => Expr::Var(name),
            Node::Iri(iri) => Expr::Iri(iri),
            _ => return self.expected("a predicate: an IRI, 'a' or a variable"),
        };
        let object = self.expression_triple_position(true)?;
        self.expect_symbol(")>>")?;
        Ok(Expr::Call(
            BuiltIn::Triple,
            vec![subject, predicate, object],
        ))
    }

    fn expression_triple_position(&mut self, object: bool) -> Parsed<Expr> {
        match self.peek().clone() {
            Token::Var(name) => {
                self.advance();
                Ok(Expr::Var(name))
            }
            Token::Iri(_) | Token::PrefixedName { .. } => Ok(Expr::Iri(self.iri()?)),
            Token::Symbol("<<(") if object => self.expression_triple_term(),
            _ => match self.literal()? {
                Some(literal) => Ok(Expr::Literal(literal)),
                None => self.expected("an IRI, a literal or a variable"),
            },
        }
    }

    /// `NIL | '(' Expression ( ',' Expression )* ')'`
    fn arguments(&mut self) -> Parsed<Vec<Expr>> {
        self.expect_symbol("(")?;
        let mut arguments = Vec::new();
        if self.eat_symbol(")") {
            return Ok(arguments);
        }
        loop {
            arguments.push(self.expression()?);
            if !self.eat_symbol(",") {
                break;
            }
        }
        self.expect_symbol(")")?;
        Ok(arguments)
    }

    fn built_in_call(&mut self) -> Parsed<Expr> {
        use BuiltIn as B;
        let Token::Word(word) = self.peek().clone() else {
            return self.expected("a function");
        };
        // The function and how many arguments it takes.
        let (function, least, most) = match word.to_ascii_uppercase().as_str() {
            "STR" => (B::Str, 1, 1),
            "LANG" => (B::Lang, 1, 1),
            "LANGMATCHES" => (B::LangMatches, 2, 2),
            "LANGDIR" => (B::LangDir, 1, 1),
            "DATATYPE" => (B::Datatype, 1, 1),
            "IRI" | "URI" => (B::Iri, 1, 1),
            "BNODE" => (B::BNode, 0, 1),
            "ABS" => (B::Abs, 1, 1),
            "CEIL" => (B::Ceil, 1, 1),
            "FLOOR" => (B::Floor, 1, 1),
            "ROUND" => (B::Round, 1, 1),
            "CONCAT" => (B::Concat, 0, usize::MAX),
            "SUBSTR" => (B::SubStr, 2, 3),
            "STRLEN" => (B::StrLen, 1, 1),
            "REPLACE" => (B::Replace, 3, 4),
            "UCASE" => (B::UCase, 1, 1),
            "LCASE" => (B::LCase, 1, 1),
            "ENCODE_FOR_URI" => (B::EncodeForUri, 1, 1),
            "CONTAINS" => (B::Contains, 2, 2),
            "STRSTARTS" => (B::StrStarts, 2, 2),
            "STRENDS" => (B::StrEnds, 2, 2),
            "STRBEFORE" => (B::StrBefore, 2, 2),
            "STRAFTER" => (B::StrAfter, 2, 2),
            "YEAR" => (B::Year, 1, 1),
            "MONTH" => (B::Month, 1, 1),
            "DAY" => (B::Day, 1, 1),
            "HOURS" => (B::Hours, 1, 1),
            "MINUTES" => (B::Minutes, 1, 1),
            "SECONDS" => (B::Seconds, 1, 1),
            "TIMEZONE" => (B::Timezone, 1, 1),
            "TZ" => (B::Tz, 1, 1),
            "NOW" => (B::Now, 0, 0),
            "UUID" => (B::Uuid, 0, 0),
            "STRUUID" => (B::StrUuid, 0, 0),
            "IF" => (B::If, 3, 3),
            "STRLANG" => (B::StrLang, 2, 2),
            "STRLANGDIR" => (B::StrLangDir, 3, 3),
            "STRDT" => (B::StrDt, 2, 2),
            "SAMETERM" => (B::SameTerm, 2, 2),
            "ISIRI" | "ISURI" => (B::IsIri, 1, 1),
            "ISBLANK" => (B::IsBlank, 1, 1),
            "ISLITERAL" => (B::IsLiteral, 1, 1),
            "ISNUMERIC" => (B::IsNumeric, 1, 1),
            "HASLANG" => (B::HasLang, 1, 1),
            "HASLANGDIR" => (B::HasLangDir, 1, 1),
            "REGEX" => (B::Regex, 2, 3),
            "ISTRIPLE" => (B::IsTriple, 1, 1),
            "TRIPLE" => (B::Triple, 3, 3),
            "SUBJECT" => (B::Subject, 1, 1),
            "PREDICATE" => (B::Predicate, 1, 1),
            "OBJECT" => (B::Object, 1, 1),
            _ => {
                return self.error(format!(
                    "{word} is not a function of SPARQL-RL; a function with another name is called by its IRI"
                ));
            }
        };
        let call_at = self.at;
        self.advance();
        if !self.is_symbol("(") {
            return self.expected(&format!("the arguments of {word}, in brackets"));
        }
        let arguments = self.arguments()?;
        if arguments.len() < least || arguments.len() > most {
            let takes = if least == most {
                least.to_string()
            } else if most == usize::MAX {
                format!("at least {least}")
            } else {
                format!("{least} to {most}")
            };
            return self.error_at(
                call_at,
                format!("{word} takes {takes} arguments, not {}", arguments.len()),
            );
        }
        Ok(Expr::Call(function, arguments))
    }
}

fn binary(operator: Binary, left: Expr, right: Expr) -> Expr {
    Expr::Binary(operator, Box::new(left), Box::new(right))
}

/// The triple that says `reifier` reifies `triple`.
fn reifies(reifier: &Node, triple: &TripleNode) -> TripleNode {
    TripleNode {
        subject: reifier.clone(),
        predicate: iri_node(rdf::REIFIES),
        object: Node::Triple(Box::new(triple.clone())),
    }
}
