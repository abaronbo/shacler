//! The compiled form of a shapes graph.
//!
//! A shapes graph is compiled once into this immutable model; validation then
//! never looks at shape triples again (except for `sh:closed sh:ByTypes`,
//! which is defined as a walk over the shapes graph).

use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::path::Path;
use crate::rdf::{Graph, Literal, NamedNode, Term};
use crate::sparql::Query;

/// Index of a shape in [`Compiled::shapes`].
pub(crate) type ShapeId = usize;

/// A node expression.
///
/// SHACL Core only has constants and SHACL-SPARQL adds the two query-based
/// expressions; the function library of the Node Expressions document will
/// add more variants here.
#[derive(Clone, Debug)]
pub(crate) enum Expr {
    /// An IRI, literal or triple term that evaluates to itself.
    Constant(Term),
    /// `sh:select` or `sh:sparqlExpr`: the bindings of the only variable the
    /// query projects, with the focus node pre-bound to `$this`.
    Select(Box<Query>),
}

/// The value of `sh:sparql`: a SPARQL-based constraint.
#[derive(Clone, Debug)]
pub(crate) struct SparqlConstraint {
    /// The constraint's node in the shapes graph, for `sh:sourceConstraint`.
    pub node: Term,
    /// The `sh:select` query, with `$PATH` already replaced for a property
    /// shape.
    pub query: Query,
}

/// A constraint of a SPARQL-based constraint component: the parameter values
/// a shape gives, and the validator chosen for the shape.
#[derive(Clone, Debug)]
pub(crate) struct ComponentConstraint {
    /// Parameter name and value, for the parameters the shape has.
    pub parameters: Vec<(String, Term)>,
    /// The validator's query, with `$PATH` already replaced.
    pub query: Query,
    /// True for an ASK-based validator, which runs once per value node and
    /// reports the value nodes for which the answer is false.
    pub ask: bool,
}

/// A target declaration of a shape.
#[derive(Clone, Debug)]
pub(crate) enum Target {
    /// `sh:targetNode`
    Node(Expr),
    /// `sh:targetClass`, or the shape itself when it is also a class.
    Class(Term),
    /// `sh:targetSubjectsOf`
    SubjectsOf(NamedNode),
    /// `sh:targetObjectsOf`
    ObjectsOf(NamedNode),
    /// `sh:targetWhere`
    Where(ShapeId),
}

/// Why a shape cannot be used for validation.
#[derive(Clone, Debug)]
pub(crate) enum Problem {
    /// The shape breaks a SHACL syntax rule.
    IllFormed(String),
    /// The shape uses a feature that is not implemented.
    Unsupported(String),
}

/// A compiled shape.
#[derive(Clone, Debug)]
pub(crate) struct Shape {
    /// The shape's node in the shapes graph.
    pub node: Term,
    /// The path, for property shapes.
    pub path: Option<Path>,
    pub targets: Vec<Target>,
    /// True if the shapes graph states targets for the shape, even ones that
    /// could not be compiled.
    pub declares_targets: bool,
    pub deactivated: Option<Expr>,
    /// Shapes a focus node must conform to before this shape applies.
    pub conditions: Vec<ShapeId>,
    pub severity: Option<NamedNode>,
    pub messages: Vec<Literal>,
    /// `sh:values`
    pub values: Option<Expr>,
    /// `sh:defaultValue`
    pub default_value: Option<Expr>,
    pub constraints: Vec<Constraint>,
    /// Set if the shape must not be used; raised as a failure on first use.
    pub problem: Option<Problem>,
}

/// One constraint of a shape, with the settings attached to it through
/// reifiers of the triples that declare it.
#[derive(Clone, Debug)]
pub(crate) struct Constraint {
    /// IRI of the constraint component.
    pub component: NamedNode,
    pub kind: ConstraintKind,
    pub severity: Option<NamedNode>,
    pub messages: Vec<Literal>,
    pub deactivated: Option<Expr>,
}

/// The operator of a value-range constraint, as `bound OP value`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RangeOp {
    MinExclusive,
    MinInclusive,
    MaxExclusive,
    MaxInclusive,
}

/// A bit set of node kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NodeKinds(pub u8);

impl NodeKinds {
    pub const IRI: u8 = 1;
    pub const BLANK_NODE: u8 = 2;
    pub const LITERAL: u8 = 4;
    pub const TRIPLE_TERM: u8 = 8;

    /// True if the term's kind is in the set.
    pub fn matches(self, term: &Term) -> bool {
        let kind = match term {
            Term::NamedNode(_) => Self::IRI,
            Term::BlankNode(_) => Self::BLANK_NODE,
            Term::Literal(_) => Self::LITERAL,
            Term::Triple(_) => Self::TRIPLE_TERM,
        };
        self.0 & kind != 0
    }
}

/// The parameters of a constraint, one variant per constraint component.
#[derive(Clone, Debug)]
pub(crate) enum ConstraintKind {
    Class(Vec<Term>),
    Datatype(Vec<NamedNode>),
    NodeKind(NodeKinds),
    MinCount(i128),
    MaxCount(i128),
    Range(RangeOp, Term),
    MinLength(i128),
    MaxLength(i128),
    Pattern(Regex),
    SingleLine(bool),
    LanguageIn(Vec<String>),
    UniqueLang(bool),
    MemberShape(ShapeId),
    MinListLength(i128),
    MaxListLength(i128),
    UniqueMembers(bool),
    Equals(Path),
    Disjoint(Path),
    SubsetOf(Path),
    LessThan(Path),
    LessThanOrEquals(Path),
    Not(ShapeId),
    And(Vec<ShapeId>),
    Or(Vec<ShapeId>),
    Xone(Vec<ShapeId>),
    Node(ShapeId),
    Property(ShapeId),
    SomeValue(ShapeId),
    QualifiedMin {
        shape: ShapeId,
        count: i128,
        siblings: Vec<ShapeId>,
    },
    QualifiedMax {
        shape: ShapeId,
        count: i128,
        siblings: Vec<ShapeId>,
    },
    Reifier {
        shape: ShapeId,
        required: bool,
    },
    Closed {
        /// `sh:closed sh:ByTypes`: the allowed properties come from the
        /// value node's types instead of from `allowed`.
        by_types: bool,
        /// Predicates of the shape's property shapes.
        allowed: HashSet<NamedNode>,
        /// `sh:ignoredProperties`
        ignored: HashSet<NamedNode>,
    },
    HasValue(Term),
    In(Vec<Term>),
    RootClass(Vec<Term>),
    UniqueValuesFor(Vec<NamedNode>),
    Sparql(Box<SparqlConstraint>),
    Component(Box<ComponentConstraint>),
}

impl ConstraintKind {
    /// True for components whose validator checks nodes against other
    /// shapes, or needs the shape's targets.
    pub fn refers_to_shapes(&self) -> bool {
        matches!(
            self,
            Self::MemberShape(_)
                | Self::Not(_)
                | Self::And(_)
                | Self::Or(_)
                | Self::Xone(_)
                | Self::Node(_)
                | Self::Property(_)
                | Self::SomeValue(_)
                | Self::QualifiedMin { .. }
                | Self::QualifiedMax { .. }
                | Self::Reifier { .. }
                | Self::UniqueValuesFor(_)
        )
    }

    /// True for the components whose validator runs a SPARQL query.
    pub fn runs_query(&self) -> bool {
        matches!(self, Self::Sparql(_) | Self::Component(_))
    }
}

/// A compiled shapes graph.
#[derive(Debug)]
pub(crate) struct Compiled {
    /// The shapes graph itself.
    pub graph: Graph,
    pub shapes: Vec<Shape>,
    pub by_node: HashMap<Term, ShapeId>,
    /// `rdfs:Class` and the classes the shapes graph declares as its subclasses.
    pub class_types: HashSet<Term>,
    /// `sh:NodeShape` and its subclasses in the shapes graph.
    pub node_shape_types: HashSet<Term>,
}
