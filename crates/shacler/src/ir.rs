//! The compiled form of a shapes graph.
//!
//! A shapes graph is compiled once into this immutable model; validation then
//! never looks at shape triples again (except for `sh:closed sh:ByTypes`,
//! which is defined as a walk over the shapes graph, and for a node
//! expression that is handed to the engine after compilation).

use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::path::Path;
use crate::rdf::{Graph, Literal, NamedNode, Term, Triple};
use crate::sparql::{Aggregate, Declared, Query, SparqlFunction};

/// Index of a shape in [`Compiled::shapes`].
pub(crate) type ShapeId = usize;

/// Index of a custom function in [`Compiled::functions`].
pub(crate) type FunctionId = usize;

/// The key of an arg expression.
#[derive(Clone, Debug)]
pub(crate) enum ArgKey {
    /// `shnex:arg 0`: an argument of a custom list parameter function.
    Index(usize),
    /// `shnex:arg ex:param`: an argument of a custom named parameter function.
    Name(NamedNode),
}

/// A node expression.
///
/// The variants follow the function library of SHACL 1.2 Node Expressions,
/// plus the two query-based expressions of SHACL-SPARQL. An expression is
/// evaluated for a focus node and a scope, and produces a list of nodes in
/// which order and duplicates matter.
#[derive(Clone, Debug)]
pub(crate) enum Expr {
    /// An IRI, literal or triple term that evaluates to itself.
    Constant(Term),
    /// A blank node without triples: no nodes.
    Empty,
    /// A list of constants.
    List(Vec<Term>),
    /// `shnex:var`
    Var(String),
    /// `shnex:arg`
    Arg(ArgKey),
    /// `shnex:pathValues`, from the node `focus` produces or else from the
    /// focus node.
    PathValues {
        path: Path,
        focus: Option<Box<Expr>>,
    },
    /// `shnex:exists`
    Exists(Box<Expr>),
    /// `shnex:if`
    If {
        condition: Box<Expr>,
        then: Option<Box<Expr>>,
        otherwise: Option<Box<Expr>>,
    },
    /// `shnex:distinct`
    Distinct(Box<Expr>),
    /// `shnex:intersection`
    Intersection(Vec<Expr>),
    /// `shnex:concat`
    Concat(Vec<Expr>),
    /// `shnex:remove`
    Remove { nodes: Box<Expr>, remove: Box<Expr> },
    /// `shnex:filterShape`
    FilterShape { nodes: Box<Expr>, shape: ShapeId },
    /// `shnex:limit`
    Limit { nodes: Box<Expr>, limit: usize },
    /// `shnex:offset`
    Offset { nodes: Box<Expr>, offset: usize },
    /// `shnex:orderBy`
    OrderBy {
        nodes: Box<Expr>,
        key: Box<Expr>,
        descending: bool,
    },
    /// `shnex:flatMap`; without `nodes`, the input is the focus node.
    FlatMap {
        nodes: Option<Box<Expr>>,
        map: Box<Expr>,
    },
    /// `shnex:findFirst`; without `nodes`, the input is the focus node.
    FindFirst {
        nodes: Option<Box<Expr>>,
        shape: ShapeId,
    },
    /// `shnex:matchAll`; without `nodes`, the input is the focus node.
    MatchAll {
        nodes: Option<Box<Expr>>,
        shape: ShapeId,
    },
    /// `shnex:count`
    Count(Box<Expr>),
    /// `shnex:min`, `shnex:max` and `shnex:sum`
    Aggregate(Aggregate, Box<Expr>),
    /// `shnex:instancesOf`
    InstancesOf(Box<Expr>),
    /// `shnex:nodesMatching`
    NodesMatching(ShapeId),
    /// `shnex:conformsToShape ( node shape )`
    ConformsToShape(Box<Expr>, Box<Expr>),
    /// One of the `sparql:` functions, applied to its arguments.
    Sparql(Box<SparqlFunction>, Vec<Expr>),
    /// A custom list parameter function, applied to its arguments.
    CallList {
        function: FunctionId,
        arguments: Vec<Expr>,
    },
    /// A custom named parameter function with the argument expressions the
    /// call gives for its parameters.
    CallNamed {
        function: FunctionId,
        arguments: Vec<(NamedNode, Expr)>,
    },
    /// `sh:select` or `sh:sparqlExpr`: the bindings of the only variable the
    /// query projects, with the focus node pre-bound to `$this` and the scope
    /// variables pre-bound under their names.
    Select(Box<Query>),
}

/// A custom node expression function declared in the shapes graph: an IRI
/// with a `sh:bodyExpression`.
#[derive(Clone, Debug)]
pub(crate) struct Function {
    pub iri: NamedNode,
    /// The body, or why it cannot be used.
    pub body: Result<Expr, Problem>,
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

/// The value of `sh:expression`: a node expression that must produce exactly
/// `true` for every value node.
#[derive(Clone, Debug)]
pub(crate) struct ExpressionConstraint {
    /// The expression's node in the shapes graph, for `sh:sourceConstraint`.
    pub node: Term,
    /// The triples that describe `node` if it is a blank node: its deep copy
    /// for the results graph.
    pub copy: Vec<Triple>,
    pub expr: Expr,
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

/// Index of a rule in [`Compiled::rules`].
pub(crate) type RuleId = usize;

/// How a rule produces triples: the execution instructions of the rule type
/// that was chosen for it.
#[derive(Clone, Debug)]
pub(crate) enum RuleKind {
    /// `sh:TripleRule`: a triple for every combination of the nodes the
    /// three expressions produce. A missing expression stands for the focus
    /// node.
    Triple {
        subject: Option<Expr>,
        predicate: Option<Expr>,
        object: Option<Expr>,
    },
    /// `sh:SPARQLRule`, or an instance of a SPARQL rule template: the
    /// triples of a CONSTRUCT query, with the parameter values of the
    /// template pre-bound under their names.
    Construct {
        query: Box<Query>,
        parameters: Vec<(String, Term)>,
    },
}

/// An inference rule.
#[derive(Clone, Debug)]
pub(crate) struct Rule {
    /// The rule's node in the shapes graph.
    pub node: Term,
    /// The shapes that link to the rule with `sh:rule`. A rule without any
    /// is a global rule.
    pub shapes: Vec<ShapeId>,
    /// True if some shape links to the rule, even one that is not compiled.
    pub shape_rule: bool,
    /// Shapes a target node must conform to before it is a focus node.
    pub conditions: Vec<ShapeId>,
    pub deactivated: bool,
    /// `sh:layer`, a numeric literal; 0 by default.
    pub layer: Term,
    /// `sh:order`, a numeric literal; 0 by default.
    pub order: Term,
    pub run_once: bool,
    /// `sh:expectedPredicate`
    pub expected: Vec<NamedNode>,
    /// The first value of `sh:ruleProcessor`: the rule asks for processing
    /// that this engine does not have.
    pub processor: Option<Term>,
    /// What executes the rule, or why it cannot be executed.
    pub kind: Result<RuleKind, RuleProblem>,
}

/// Why a rule cannot be executed.
#[derive(Clone, Debug)]
pub(crate) enum RuleProblem {
    /// The rule breaks a syntax rule, or uses a feature that is not
    /// implemented.
    Shapes(Problem),
    /// The rule is fine, but nothing in this engine can execute it.
    Rule(String),
}

/// A rule set: an IRI that is an instance of `sh:RuleSet`.
#[derive(Clone, Debug, Default)]
pub(crate) struct RuleSet {
    /// `sh:hasRule`
    pub rules: Vec<RuleId>,
    /// `sh:includesRuleSet`
    pub includes: Vec<Term>,
    /// The first value of `sh:ruleProcessor`.
    pub processor: Option<Term>,
    /// Set if the rule set breaks a syntax rule.
    pub problem: Option<String>,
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
    Expression(Box<ExpressionConstraint>),
    /// `sh:nodeByExpression`: the expression produces the shapes that each
    /// value node must conform to.
    NodeByExpression(Box<Expr>),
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

    /// True for the components whose validator evaluates a node expression.
    pub fn evaluates_expression(&self) -> bool {
        matches!(self, Self::Expression(_) | Self::NodeByExpression(_))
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
    /// The custom node expression functions the shapes graph declares.
    pub functions: Vec<Function>,
    /// How node expressions in the graph refer to those functions.
    pub function_index: FunctionIndex,
    /// For each predicate, the property shapes with that predicate as path
    /// that derive values with `sh:values` or `sh:defaultValue`.
    pub derived: HashMap<NamedNode, Vec<ShapeId>>,
    /// For each shape, the shapes that refer to it with `sh:property`.
    pub parents: Vec<Vec<ShapeId>>,
    /// The inference rules of the shapes graph, in a stable order.
    pub rules: Vec<Rule>,
    /// The rule sets of the shapes graph, by their IRI.
    pub rule_sets: HashMap<Term, RuleSet>,
    /// The values of `sh:entailment`, in a stable order.
    pub entailment: Vec<Term>,
}

/// The names under which the custom functions of a shapes graph are called.
#[derive(Clone, Debug, Default)]
pub(crate) struct FunctionIndex {
    /// List parameter functions by their IRI, which is the property a call
    /// uses.
    pub list: HashMap<String, FunctionId>,
    /// Named parameter functions by the properties of their key parameters.
    pub keys: HashMap<String, FunctionId>,
    /// The parameters of each named parameter function, by function.
    pub parameters: HashMap<FunctionId, Vec<NamedNode>>,
    /// Declarations that break a syntax rule, by function.
    pub problems: HashMap<FunctionId, String>,
    /// The list parameter functions that queries can call as SPARQL
    /// functions, with the parameters they declare as optional.
    pub declared: Declared,
}
