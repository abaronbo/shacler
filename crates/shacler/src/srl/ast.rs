//! The abstract syntax of SPARQL-RL: what the parser produces and what the
//! checks and the evaluation read.
//!
//! The abbreviations of the concrete syntax are gone here. Collections,
//! blank node property lists, reified triples, annotations and paths have
//! been expanded into triples, so a head is a list of triple templates and a
//! body a list of rule elements, as in the specification.

use crate::rdf::{Literal, NamedNode};

/// A position of a triple in a data block, a head or a body.
///
/// The syntax is symmetric: a literal or a triple term can be written as a
/// subject. Such a triple is not an RDF triple; it matches nothing and is
/// not inferred.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Node {
    Iri(NamedNode),
    Literal(Literal),
    /// A blank node, numbered within its data blocks, head or body. In a
    /// head it stands for a fresh blank node per solution, in a body for a
    /// variable.
    Blank(usize),
    /// A variable, by name. Not in data blocks.
    Var(String),
    /// A triple term, or a pattern or template for one.
    Triple(Box<TripleNode>),
}

/// A triple of a data block, a triple template or a triple pattern.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct TripleNode {
    pub subject: Node,
    pub predicate: Node,
    pub object: Node,
}

impl Node {
    /// Calls `visit` for every variable and blank node in the node.
    pub fn visit(&self, visit: &mut dyn FnMut(&Node)) {
        match self {
            Node::Var(_) | Node::Blank(_) => visit(self),
            Node::Triple(triple) => triple.visit(visit),
            Node::Iri(_) | Node::Literal(_) => {}
        }
    }

    /// True if a variable occurs inside a triple term of this node.
    fn has_variable_in_triple_term(&self) -> bool {
        let Node::Triple(triple) = self else {
            return false;
        };
        let mut found = false;
        triple.visit(&mut |node| found |= matches!(node, Node::Var(_)));
        found
    }
}

impl TripleNode {
    /// Calls `visit` for every variable and blank node in the triple.
    pub fn visit(&self, visit: &mut dyn FnMut(&Node)) {
        self.subject.visit(visit);
        self.predicate.visit(visit);
        self.object.visit(visit);
    }

    /// The names of the variables in the triple.
    pub fn variables(&self) -> Vec<&str> {
        fn collect<'a>(node: &'a Node, names: &mut Vec<&'a str>) {
            match node {
                Node::Var(name) => {
                    if !names.contains(&name.as_str()) {
                        names.push(name);
                    }
                }
                Node::Triple(triple) => {
                    collect(&triple.subject, names);
                    collect(&triple.predicate, names);
                    collect(&triple.object, names);
                }
                Node::Iri(_) | Node::Literal(_) | Node::Blank(_) => {}
            }
        }
        let mut names = Vec::new();
        collect(&self.subject, &mut names);
        collect(&self.predicate, &mut names);
        collect(&self.object, &mut names);
        names
    }
}

/// The operators with two operands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binary {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    Greater,
    LessOrEqual,
    GreaterOrEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
}

/// The operators with one operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unary {
    Not,
    Plus,
    Minus,
}

/// The built-in functions and functional forms, named as in the grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuiltIn {
    Str,
    Lang,
    LangMatches,
    LangDir,
    Datatype,
    Iri,
    BNode,
    Abs,
    Ceil,
    Floor,
    Round,
    Concat,
    SubStr,
    StrLen,
    Replace,
    UCase,
    LCase,
    EncodeForUri,
    Contains,
    StrStarts,
    StrEnds,
    StrBefore,
    StrAfter,
    Year,
    Month,
    Day,
    Hours,
    Minutes,
    Seconds,
    Timezone,
    Tz,
    Now,
    Uuid,
    StrUuid,
    If,
    StrLang,
    StrLangDir,
    StrDt,
    SameTerm,
    IsIri,
    IsBlank,
    IsLiteral,
    IsNumeric,
    HasLang,
    HasLangDir,
    Regex,
    IsTriple,
    Triple,
    Subject,
    Predicate,
    Object,
}

/// An expression of a `FILTER` or a `SET`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expr {
    Iri(NamedNode),
    Literal(Literal),
    Var(String),
    Unary(Unary, Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
    /// `IN`, or `NOT IN` if the flag is set: the operand and the list.
    In(bool, Box<Expr>, Vec<Expr>),
    /// A built-in function or functional form.
    Call(BuiltIn, Vec<Expr>),
    /// A function named by an IRI.
    Function(NamedNode, Vec<Expr>),
}

impl Expr {
    /// Calls `visit` with the name of every variable the expression mentions.
    pub fn variables(&self, visit: &mut dyn FnMut(&str)) {
        match self {
            Expr::Iri(_) | Expr::Literal(_) => {}
            Expr::Var(name) => visit(name),
            Expr::Unary(_, operand) => operand.variables(visit),
            Expr::Binary(_, left, right) => {
                left.variables(visit);
                right.variables(visit);
            }
            Expr::Call(_, arguments) | Expr::Function(_, arguments) => {
                for argument in arguments {
                    argument.variables(visit);
                }
            }
            Expr::In(_, operand, list) => {
                operand.variables(visit);
                for member in list {
                    member.variables(visit);
                }
            }
        }
    }
}

/// The aggregation functions of a group element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AggregateName {
    Count,
    Min,
    Max,
    Sum,
}

/// An aggregation function with its argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Aggregate {
    pub name: AggregateName,
    /// The variable to aggregate; `None` is `*`, which only `COUNT` takes.
    pub argument: Option<String>,
    /// `DISTINCT`, which only `COUNT` takes.
    pub distinct: bool,
}

/// A rule element.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Element {
    /// A triple pattern.
    Triple(TripleNode),
    Filter(Expr),
    /// `NOT`: the inner elements are triple patterns and filters. With
    /// `ground` they are matched against the base graph.
    Not {
        ground: bool,
        inner: Vec<Element>,
    },
    /// `SET`: the assignment variable and its expression.
    Set {
        variable: String,
        expression: Expr,
    },
    /// `GROUP`: the pattern is made of triple patterns, filters and
    /// assignments.
    Group {
        keys: Vec<String>,
        pattern: Vec<Element>,
        aggregates: Vec<(String, Aggregate)>,
    },
}

/// A rule.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Rule {
    /// The IRI the rule is given after `RULE`, if any.
    pub name: Option<NamedNode>,
    /// The line of the keyword `RULE`, counted from 1.
    pub line: usize,
    pub head: Vec<TripleNode>,
    pub body: Vec<Element>,
    /// `WHERE GROUND`: the body is matched against the base graph only.
    pub ground: bool,
}

impl Rule {
    /// True for a run-once rule: one with an assignment or a group in its
    /// body, a blank node in its head, or a variable inside a triple term of
    /// its head.
    pub fn run_once(&self) -> bool {
        let in_body = self
            .body
            .iter()
            .any(|element| matches!(element, Element::Set { .. } | Element::Group { .. }));
        let in_head = self.head.iter().any(|template| {
            let mut blank = false;
            template.visit(&mut |node| blank |= matches!(node, Node::Blank(_)));
            blank
                || template.subject.has_variable_in_triple_term()
                || template.object.has_variable_in_triple_term()
        });
        in_body || in_head
    }

    /// How the rule is named in messages.
    pub fn label(&self) -> String {
        match &self.name {
            Some(name) => format!("rule <{}> (line {})", name.as_str(), self.line),
            None => format!("the rule at line {}", self.line),
        }
    }
}

/// A rule set as written: one document.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Document {
    pub rules: Vec<Rule>,
    /// The triples of all `DATA` blocks.
    pub data: Vec<TripleNode>,
    /// The IRIs of the `IMPORTS` declarations.
    pub imports: Vec<NamedNode>,
    /// The prefixes in force at the end of the document, as (prefix,
    /// namespace) pairs.
    pub prefixes: Vec<(String, String)>,
}
