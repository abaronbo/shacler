//! SPARQL queries inside shapes: parsing, the restrictions SHACL puts on
//! them, `$PATH` substitution, pre-binding and execution.
//!
//! This module and the dataset adapter in [`crate::rdf::query`] are the only
//! places that name `spargebra` and `spareval`.
//!
//! Pre-binding follows the definition in SHACL 1.2 SPARQL Extensions
//! (appendix "Pre-binding of Variables in SPARQL Queries"): every basic graph
//! pattern, property path pattern and `GRAPH ?var` pattern of the query is
//! joined with a one-row table of the pre-bound variables. That is done on
//! the query algebra, once per execution. The join is written as a lateral
//! join with the table on the left, so the evaluator looks the pattern up
//! with the pre-bound values in place instead of scanning for all matches.

use std::collections::HashMap;

use spareval::{QueryEvaluator, QueryResults};
use spargebra::SparqlParser;
use spargebra::algebra::{
    AggregateExpression, AggregateFunction, Expression, Function, GraphPattern, OrderExpression,
    PropertyPathExpression,
};
use spargebra::term::{
    GroundTerm, GroundTriple, NamedNodePattern, TermPattern, TriplePattern, Variable,
};

use crate::path::Path;
use crate::rdf::query::{BASE_GRAPH, skolem_iri};
use crate::rdf::{Graph, Literal, NamedNode, NamedOrBlankNode, Term, Triple, named};
use crate::srl::ast;
use crate::vocab::xsd;

/// True: this build can run SPARQL queries.
pub(crate) const AVAILABLE: bool = true;

/// Name of the variable that stands for the path of a property shape.
const PATH: &str = "PATH";

/// Stands for "no value" in the argument list of a function declared in the
/// shapes graph: an argument of an optional parameter that is an error is
/// replaced by this IRI, because the evaluator does not call a function with
/// an argument in error.
const UNBOUND: &str = "urn:x-shacl-rs:unbound";

/// The functions a shapes graph declares for use in queries: for each IRI,
/// whether the parameter at each index is optional.
pub(crate) type Declared = HashMap<String, Vec<bool>>;

/// A function declared in the shapes graph as the evaluator calls it. An
/// argument without a value is `None`; `None` as the result is an error.
pub(crate) type CustomFunction = Box<dyn Fn(&[Option<Term>]) -> Option<Term> + Send + Sync>;

/// True if a function with this IRI is built into the evaluator, so a
/// declaration in a shapes graph must not replace it.
pub(crate) fn is_built_in(iri: &str) -> bool {
    CASTS.contains(&iri)
}

/// The functions with an IRI as name that the evaluator knows: the casts.
const CASTS: [&str; 12] = [
    xsd::STRING,
    xsd::BOOLEAN,
    xsd::INTEGER,
    xsd::DECIMAL,
    xsd::FLOAT,
    xsd::DOUBLE,
    xsd::DATE_TIME,
    xsd::DATE,
    xsd::TIME,
    xsd::DURATION,
    xsd::YEAR_MONTH_DURATION,
    xsd::DAY_TIME_DURATION,
];

/// Why a query from a shapes graph cannot be used.
#[derive(Clone, Debug)]
pub(crate) struct QueryError {
    pub message: String,
    /// True if the query is fine but needs something that is not
    /// implemented; false if it breaks a rule.
    pub unsupported: bool,
}

impl QueryError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unsupported: false,
        }
    }

    fn unsupported(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unsupported: true,
        }
    }
}

type Checked = Result<(), QueryError>;

/// The query forms SHACL uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Select,
    Ask,
    /// The query of a SPARQL rule. Without variables to pre-bind, it is not
    /// held to the restrictions that pre-binding brings, and `$PATH` is an
    /// ordinary variable in it.
    Construct,
}

/// A query from a shapes graph, parsed and checked.
#[derive(Clone, Debug)]
pub(crate) struct Query {
    query: spargebra::Query,
    /// The variables of the SELECT clause, in order.
    projected: Vec<String>,
    /// The variables the query assigns with `AS` or `VALUES`, which must not
    /// be pre-bound when it runs.
    assigned: Vec<String>,
}

/// One row of a SELECT result.
#[derive(Clone, Debug, Default)]
pub(crate) struct Solution(Vec<(String, Term)>);

impl Solution {
    /// The binding of a variable.
    pub fn get(&self, name: &str) -> Option<&Term> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, t)| t)
    }
}

/// True if `name` can be used as a SPARQL variable name.
pub(crate) fn is_variable_name(name: &str) -> bool {
    Variable::new(name).is_ok()
}

impl Query {
    /// Parses a query and checks it against the rules for queries that run
    /// with pre-bound variables.
    ///
    /// `prefixes` are (prefix, namespace) pairs; the query can still declare
    /// or redeclare prefixes itself. `prebound` names the variables that may
    /// be pre-bound when the query runs; variables that only turn out to be
    /// pre-bound at that time are checked then. `declared` lists the
    /// functions the shapes graph declares.
    pub fn parse(
        text: &str,
        prefixes: &[(String, String)],
        form: Form,
        prebound: &[&str],
        declared: &Declared,
    ) -> Result<Self, QueryError> {
        let mut parser = SparqlParser::new();
        for (prefix, namespace) in prefixes {
            parser = parser.with_prefix(prefix, namespace).map_err(|e| {
                QueryError::invalid(format!(
                    "the namespace <{namespace}> of prefix \"{prefix}\" is not an IRI: {e}"
                ))
            })?;
        }
        let mut query = parser
            .parse_query(text)
            .map_err(|e| QueryError::invalid(syntax_error(&e.to_string())))?;
        let (pattern, dataset) = match (&query, form) {
            (
                spargebra::Query::Select {
                    pattern, dataset, ..
                },
                Form::Select,
            )
            | (
                spargebra::Query::Ask {
                    pattern, dataset, ..
                },
                Form::Ask,
            )
            | (
                spargebra::Query::Construct {
                    pattern, dataset, ..
                },
                Form::Construct,
            ) => (pattern, dataset),
            (_, Form::Select) => {
                return Err(QueryError::invalid("the query must be a SELECT query"));
            }
            (_, Form::Ask) => return Err(QueryError::invalid("the query must be an ASK query")),
            (_, Form::Construct) => {
                return Err(QueryError::invalid("the query must be a CONSTRUCT query"));
            }
        };
        if dataset.is_some() {
            return Err(QueryError::unsupported(
                "FROM and FROM NAMED are not supported: queries run against the data graph",
            ));
        }
        let limits = Limits {
            prebound,
            declared,
            path: form != Form::Construct,
            prebinding: form != Form::Construct || !prebound.is_empty(),
        };
        check_pattern(pattern, &limits)?;
        let projected = projection(pattern);
        let mut assigned = Vec::new();
        assigned_variables(pattern, &mut assigned);
        // An argument of an optional parameter may be an error: the function
        // is then called without a value for it.
        if !declared.is_empty() {
            let pattern = pattern_of(&mut query);
            *pattern = map_pattern(
                std::mem::take(pattern),
                &Rewrite {
                    leaf: &|leaf| leaf,
                    call: &|name, arguments| optional_arguments(declared, name, arguments),
                    now: None,
                },
            );
        }
        Ok(Self {
            query,
            projected,
            assigned,
        })
    }

    /// The variables of the SELECT clause.
    pub fn projected(&self) -> &[String] {
        &self.projected
    }

    /// True if the SELECT clause has this variable.
    pub fn projects(&self, name: &str) -> bool {
        self.projected.iter().any(|v| v == name)
    }

    /// The query with every triple pattern that has `$PATH` as its predicate
    /// replaced by the path of a property shape.
    pub fn with_path(&self, path: &Path) -> Self {
        let mut copy = self.clone();
        let expression = path_expression(path);
        let pattern = pattern_of(&mut copy.query);
        *pattern = map_pattern(
            std::mem::take(pattern),
            &Rewrite::leaves(&|leaf| substitute_path(leaf, &expression)),
        );
        copy
    }

    /// Runs the query over `data` with the given variables pre-bound.
    fn run<'a>(
        &self,
        engine: &'a Engine,
        data: &'a Graph,
        bindings: &[(&str, &Term)],
    ) -> Result<QueryResults<'a>, String> {
        if let Some((name, _)) = bindings
            .iter()
            .find(|(name, _)| self.assigned.iter().any(|a| a == name))
        {
            return Err(format!(
                "the variable ${name} is pre-bound, so the query must not assign it with AS or VALUES"
            ));
        }
        let mut query = self.query.clone();
        let variables: Vec<Variable> = bindings
            .iter()
            .map(|(name, _)| Variable::new_unchecked(*name))
            .collect();
        let row: Vec<Option<GroundTerm>> = bindings
            .iter()
            .map(|(_, term)| Some(ground(term)))
            .collect();
        let construct = matches!(query, spargebra::Query::Construct { .. });
        let pattern = pattern_of(&mut query);
        *pattern = map_pattern(
            std::mem::take(pattern),
            &Rewrite {
                leaf: &|leaf| {
                    let leaf = zero_length(leaf, &variables);
                    if variables.is_empty() {
                        leaf
                    } else {
                        insert_values(leaf, &variables, &row)
                    }
                },
                call: &|_, arguments| arguments,
                now: engine.now.as_ref(),
            },
        );
        // The template of a CONSTRUCT query can use a pre-bound variable
        // that no pattern binds, as in `CONSTRUCT { $this a ex:T } WHERE {}`.
        // Joining the solutions with the pre-bound values gives it its value
        // there too.
        if construct && !variables.is_empty() {
            *pattern = GraphPattern::Join {
                left: Box::new(GraphPattern::Values {
                    variables,
                    bindings: vec![row],
                }),
                right: Box::new(std::mem::take(pattern)),
            };
        }
        engine.execute(data, &query)
    }

    /// The triples of a CONSTRUCT query.
    pub fn construct(
        &self,
        engine: &Engine,
        data: &Graph,
        bindings: &[(&str, &Term)],
    ) -> Result<Vec<Triple>, String> {
        let QueryResults::Graph(triples) = self.run(engine, data, bindings)? else {
            return Err("the query is not a CONSTRUCT query".to_owned());
        };
        triples
            .map(|triple| triple.map_err(|e| e.to_string()))
            .collect()
    }

    /// The solutions of a SELECT query.
    pub fn select(
        &self,
        engine: &Engine,
        data: &Graph,
        bindings: &[(&str, &Term)],
    ) -> Result<Vec<Solution>, String> {
        let QueryResults::Solutions(solutions) = self.run(engine, data, bindings)? else {
            return Err("the query is not a SELECT query".to_owned());
        };
        let mut rows = Vec::new();
        for solution in solutions {
            let solution = solution.map_err(|e| e.to_string())?;
            rows.push(Solution(
                solution
                    .iter()
                    .map(|(variable, term)| (variable.as_str().to_owned(), term.clone()))
                    .collect(),
            ));
        }
        Ok(rows)
    }

    /// The answer of an ASK query.
    pub fn ask(
        &self,
        engine: &Engine,
        data: &Graph,
        bindings: &[(&str, &Term)],
    ) -> Result<bool, String> {
        match self.run(engine, data, bindings)? {
            QueryResults::Boolean(answer) => Ok(answer),
            _ => Err("the query is not an ASK query".to_owned()),
        }
    }
}

/// A parser error in a form that fits in a message: the parser lists every
/// character class it would have accepted, which runs to several lines.
fn syntax_error(error: &str) -> String {
    const LIMIT: usize = 160;
    let (position, expected) = error
        .split_once(": expected one of ")
        .unwrap_or((error, ""));
    if expected.contains("Prefix not found") {
        return format!(
            "not a valid SPARQL query: {position}: a prefix is used that is not declared"
        );
    }
    let mut short: String = error.chars().take(LIMIT).collect();
    if short.len() < error.len() {
        short.push('…');
    }
    format!("not a valid SPARQL query: {}", short.replace('\n', " "))
}

fn pattern_of(query: &mut spargebra::Query) -> &mut GraphPattern {
    match query {
        spargebra::Query::Select { pattern, .. }
        | spargebra::Query::Ask { pattern, .. }
        | spargebra::Query::Construct { pattern, .. }
        | spargebra::Query::Describe { pattern, .. } => pattern,
    }
}

/// A pre-bound value as a constant of the query. Blank nodes become reserved
/// IRIs, which the dataset adapter turns back into the blank nodes.
fn ground(term: &Term) -> GroundTerm {
    match term {
        Term::NamedNode(iri) => GroundTerm::NamedNode(iri.clone()),
        Term::BlankNode(node) => GroundTerm::NamedNode(skolem_iri(node)),
        Term::Literal(literal) => GroundTerm::Literal(literal.clone()),
        Term::Triple(triple) => GroundTerm::Triple(Box::new(GroundTriple {
            subject: match &triple.subject {
                NamedOrBlankNode::NamedNode(iri) => iri.clone(),
                NamedOrBlankNode::BlankNode(node) => skolem_iri(node),
            },
            predicate: triple.predicate.clone(),
            object: ground(&triple.object),
        })),
    }
}

/// Values insertion for one pattern: joins it with the table of pre-bound
/// variables if it is a basic graph pattern, a path or a `GRAPH ?var`.
fn insert_values(
    leaf: GraphPattern,
    variables: &[Variable],
    row: &[Option<GroundTerm>],
) -> GraphPattern {
    if matches!(
        &leaf,
        GraphPattern::Graph {
            name: NamedNodePattern::NamedNode(_),
            ..
        }
    ) {
        return leaf;
    }
    GraphPattern::Lateral {
        left: Box::new(GraphPattern::Values {
            variables: variables.to_vec(),
            bindings: vec![row.to_vec()],
        }),
        right: Box::new(leaf),
    }
}

/// In how many ways a path matches without taking a step.
fn zero_length_matches(path: &PropertyPathExpression) -> usize {
    use PropertyPathExpression as E;
    match path {
        E::ZeroOrMore(_) | E::ZeroOrOne(_) => 1,
        E::Reverse(inner) => zero_length_matches(inner),
        E::Alternative(a, b) => zero_length_matches(a).saturating_add(zero_length_matches(b)),
        E::Sequence(a, b) => zero_length_matches(a).saturating_mul(zero_length_matches(b)),
        E::NamedNode(_) | E::OneOrMore(_) | E::NegatedPropertySet(_) => 0,
    }
}

/// Makes a path that can match without taking a step do so at a term that
/// is not a node of the graph.
///
/// SPARQL defines `<a> ex:p* ?x` to have the solution `?x = <a>` whether or
/// not `<a>` occurs in the data, but the evaluator only matches a
/// zero-length path at subjects and objects of the graph. A query such as
/// `?p rdfs:subPropertyOf* rdfs:label`, on data that uses `rdfs:label` only
/// as a predicate, depends on the difference. So where an end of such a path
/// is a constant or one of the pre-bound variables, the missing solution is
/// added for the case that the term is not a node of the graph, in which
/// the path itself has no solutions.
fn zero_length(leaf: GraphPattern, prebound: &[Variable]) -> GraphPattern {
    use Expression as E;
    let GraphPattern::Path {
        subject,
        path,
        object,
    } = &leaf
    else {
        return leaf;
    };
    // An alternative can match in several ways, and SPARQL counts them.
    const MAX_COPIES: usize = 16;
    let copies = zero_length_matches(path).min(MAX_COPIES);
    if copies == 0 {
        return leaf;
    }
    let fixed = |end: &TermPattern| match end {
        TermPattern::NamedNode(iri) => Some(E::NamedNode(iri.clone())),
        TermPattern::Literal(literal) => Some(E::Literal(literal.clone())),
        TermPattern::Variable(variable) if prebound.contains(variable) => {
            Some(E::Variable(variable.clone()))
        }
        _ => None,
    };
    let bind = |variable: &Variable, term: Expression| GraphPattern::Extend {
        inner: Box::default(),
        variable: variable.clone(),
        expression: term,
    };
    // The solution without a step, and the end that has to be absent.
    let (solution, anchor) = match (fixed(subject), fixed(object), subject, object) {
        (Some(start), Some(end), _, _) => (
            GraphPattern::Filter {
                expr: E::SameTerm(Box::new(start), Box::new(end)),
                inner: Box::default(),
            },
            subject,
        ),
        (Some(start), None, _, TermPattern::Variable(variable)) => (bind(variable, start), subject),
        (None, Some(end), TermPattern::Variable(variable), _) => (bind(variable, end), object),
        _ => return leaf,
    };
    let predicate = NamedNodePattern::Variable(Variable::new_unchecked("shacl_rs_predicate"));
    let other = TermPattern::Variable(Variable::new_unchecked("shacl_rs_node"));
    let not_exists = |subject: &TermPattern, object: &TermPattern| {
        E::Not(Box::new(E::Exists(Box::new(GraphPattern::Bgp {
            patterns: vec![TriplePattern {
                subject: subject.clone(),
                predicate: predicate.clone(),
                object: object.clone(),
            }],
        }))))
    };
    let mut absent = not_exists(&other, anchor);
    if !matches!(anchor, TermPattern::Literal(_)) {
        absent = E::And(Box::new(absent), Box::new(not_exists(anchor, &other)));
    }
    let solution = GraphPattern::Filter {
        expr: absent,
        inner: Box::new(solution),
    };
    let mut pattern = leaf;
    for _ in 0..copies {
        pattern = GraphPattern::Union {
            left: Box::new(pattern),
            right: Box::new(solution.clone()),
        };
    }
    pattern
}

/// A SHACL path as a SPARQL property path.
fn path_expression(path: &Path) -> PropertyPathExpression {
    use PropertyPathExpression as E;
    let combine = |parts: &[Path], join: fn(Box<E>, Box<E>) -> E| {
        let mut parts = parts.iter().map(path_expression);
        // Sequence and alternative paths have at least two members.
        let first = parts
            .next()
            .unwrap_or_else(|| E::NegatedPropertySet(Vec::new()));
        parts.fold(first, |left, right| join(Box::new(left), Box::new(right)))
    };
    match path {
        Path::Predicate(predicate) => E::NamedNode(predicate.clone()),
        Path::Inverse(inner) => E::Reverse(Box::new(path_expression(inner))),
        Path::Sequence(parts) => combine(parts, E::Sequence),
        Path::Alternative(parts) => combine(parts, E::Alternative),
        Path::ZeroOrMore(inner) => E::ZeroOrMore(Box::new(path_expression(inner))),
        Path::OneOrMore(inner) => E::OneOrMore(Box::new(path_expression(inner))),
        Path::ZeroOrOne(inner) => E::ZeroOrOne(Box::new(path_expression(inner))),
    }
}

fn is_path_variable(pattern: &NamedNodePattern) -> bool {
    matches!(pattern, NamedNodePattern::Variable(v) if v.as_str() == PATH)
}

/// Replaces the triple patterns of a basic graph pattern that have `$PATH`
/// as predicate.
fn substitute_path(leaf: GraphPattern, path: &PropertyPathExpression) -> GraphPattern {
    let GraphPattern::Bgp { patterns } = leaf else {
        return leaf;
    };
    if !patterns.iter().any(|t| is_path_variable(&t.predicate)) {
        return GraphPattern::Bgp { patterns };
    }
    // A predicate path stays a triple pattern.
    if let PropertyPathExpression::NamedNode(predicate) = path {
        let patterns = patterns
            .into_iter()
            .map(|mut triple| {
                if is_path_variable(&triple.predicate) {
                    triple.predicate = NamedNodePattern::NamedNode(predicate.clone());
                }
                triple
            })
            .collect();
        return GraphPattern::Bgp { patterns };
    }
    let (with_path, plain): (Vec<TriplePattern>, Vec<TriplePattern>) = patterns
        .into_iter()
        .partition(|t| is_path_variable(&t.predicate));
    let mut parts: Vec<GraphPattern> = Vec::new();
    if !plain.is_empty() {
        parts.push(GraphPattern::Bgp { patterns: plain });
    }
    parts.extend(with_path.into_iter().map(|triple| GraphPattern::Path {
        subject: triple.subject,
        path: path.clone(),
        object: triple.object,
    }));
    let mut parts = parts.into_iter();
    let first = parts.next().unwrap_or_default();
    parts.fold(first, |left, right| GraphPattern::Join {
        left: Box::new(left),
        right: Box::new(right),
    })
}

/// The variables of the outermost SELECT clause.
fn projection(pattern: &GraphPattern) -> Vec<String> {
    match pattern {
        GraphPattern::Project { variables, .. } => {
            variables.iter().map(|v| v.as_str().to_owned()).collect()
        }
        GraphPattern::Distinct { inner }
        | GraphPattern::Reduced { inner }
        | GraphPattern::Slice { inner, .. }
        | GraphPattern::OrderBy { inner, .. } => projection(inner),
        _ => Vec::new(),
    }
}

/// What [`map_pattern`] changes while it rebuilds a pattern.
struct Rewrite<'a> {
    /// Applied to every basic graph pattern, path pattern and `GRAPH`
    /// pattern, including the ones inside `EXISTS`.
    leaf: &'a dyn Fn(GraphPattern) -> GraphPattern,
    /// Applied to the arguments of every call of a function named by an IRI.
    call: &'a dyn Fn(&NamedNode, Vec<Expression>) -> Vec<Expression>,
    /// What every call of `NOW()` is replaced by.
    now: Option<&'a Literal>,
}

impl<'a> Rewrite<'a> {
    /// A rewrite of the leaf patterns only.
    fn leaves(leaf: &'a dyn Fn(GraphPattern) -> GraphPattern) -> Self {
        Self {
            leaf,
            call: &|_, arguments| arguments,
            now: None,
        }
    }
}

/// Wraps the arguments of optional parameters so that an error becomes the
/// "no value" marker instead of an error of the whole call.
fn optional_arguments(
    declared: &Declared,
    name: &NamedNode,
    arguments: Vec<Expression>,
) -> Vec<Expression> {
    let Some(optional) = declared.get(name.as_str()) else {
        return arguments;
    };
    arguments
        .into_iter()
        .enumerate()
        .map(|(index, argument)| {
            if optional.get(index).copied().unwrap_or(false) {
                Expression::Coalesce(vec![argument, Expression::NamedNode(named(UNBOUND))])
            } else {
                argument
            }
        })
        .collect()
}

/// Rebuilds a pattern, applying a rewrite to its parts.
fn map_pattern(pattern: GraphPattern, rewrite: &Rewrite<'_>) -> GraphPattern {
    use GraphPattern as P;
    let leaf = rewrite.leaf;
    let sub = |p: Box<P>| Box::new(map_pattern(*p, rewrite));
    let expr = |e: Expression| map_expression(e, rewrite);
    match pattern {
        P::Bgp { .. } | P::Path { .. } => leaf(pattern),
        P::Graph { name, inner } => leaf(P::Graph {
            name,
            inner: sub(inner),
        }),
        P::Values { .. } => pattern,
        P::Join { left, right } => P::Join {
            left: sub(left),
            right: sub(right),
        },
        P::LeftJoin {
            left,
            right,
            expression,
        } => P::LeftJoin {
            left: sub(left),
            right: sub(right),
            expression: expression.map(expr),
        },
        P::Lateral { left, right } => P::Lateral {
            left: sub(left),
            right: sub(right),
        },
        P::Union { left, right } => P::Union {
            left: sub(left),
            right: sub(right),
        },
        P::Minus { left, right } => P::Minus {
            left: sub(left),
            right: sub(right),
        },
        P::Filter { expr: e, inner } => P::Filter {
            expr: expr(e),
            inner: sub(inner),
        },
        P::Extend {
            inner,
            variable,
            expression,
        } => P::Extend {
            inner: sub(inner),
            variable,
            expression: expr(expression),
        },
        P::OrderBy { inner, expression } => P::OrderBy {
            inner: sub(inner),
            expression: expression
                .into_iter()
                .map(|order| match order {
                    OrderExpression::Asc(e) => OrderExpression::Asc(expr(e)),
                    OrderExpression::Desc(e) => OrderExpression::Desc(expr(e)),
                })
                .collect(),
        },
        P::Project { inner, variables } => P::Project {
            inner: sub(inner),
            variables,
        },
        P::Distinct { inner } => P::Distinct { inner: sub(inner) },
        P::Reduced { inner } => P::Reduced { inner: sub(inner) },
        P::Slice {
            inner,
            start,
            length,
        } => P::Slice {
            inner: sub(inner),
            start,
            length,
        },
        P::Group {
            inner,
            variables,
            aggregates,
        } => P::Group {
            inner: sub(inner),
            variables,
            aggregates: aggregates
                .into_iter()
                .map(|(variable, aggregate)| {
                    let aggregate = match aggregate {
                        AggregateExpression::FunctionCall {
                            name,
                            expr: e,
                            distinct,
                        } => AggregateExpression::FunctionCall {
                            name,
                            expr: expr(e),
                            distinct,
                        },
                        other @ AggregateExpression::CountSolutions { .. } => other,
                    };
                    (variable, aggregate)
                })
                .collect(),
        },
        P::Service {
            name,
            inner,
            silent,
        } => P::Service {
            name,
            inner: sub(inner),
            silent,
        },
    }
}

fn map_expression(expression: Expression, rewrite: &Rewrite<'_>) -> Expression {
    use Expression as E;
    let sub = |e: Box<E>| Box::new(map_expression(*e, rewrite));
    let all = |list: Vec<E>| -> Vec<E> {
        list.into_iter()
            .map(|e| map_expression(e, rewrite))
            .collect()
    };
    match expression {
        E::NamedNode(_) | E::Literal(_) | E::Variable(_) | E::Bound(_) => expression,
        E::Exists(pattern) => E::Exists(Box::new(map_pattern(*pattern, rewrite))),
        E::Or(l, r) => E::Or(sub(l), sub(r)),
        E::And(l, r) => E::And(sub(l), sub(r)),
        E::Equal(l, r) => E::Equal(sub(l), sub(r)),
        E::SameTerm(l, r) => E::SameTerm(sub(l), sub(r)),
        E::Greater(l, r) => E::Greater(sub(l), sub(r)),
        E::GreaterOrEqual(l, r) => E::GreaterOrEqual(sub(l), sub(r)),
        E::Less(l, r) => E::Less(sub(l), sub(r)),
        E::LessOrEqual(l, r) => E::LessOrEqual(sub(l), sub(r)),
        E::Add(l, r) => E::Add(sub(l), sub(r)),
        E::Subtract(l, r) => E::Subtract(sub(l), sub(r)),
        E::Multiply(l, r) => E::Multiply(sub(l), sub(r)),
        E::Divide(l, r) => E::Divide(sub(l), sub(r)),
        E::In(l, list) => E::In(sub(l), all(list)),
        E::UnaryPlus(e) => E::UnaryPlus(sub(e)),
        E::UnaryMinus(e) => E::UnaryMinus(sub(e)),
        E::Not(e) => E::Not(sub(e)),
        E::If(c, t, e) => E::If(sub(c), sub(t), sub(e)),
        E::Coalesce(list) => E::Coalesce(all(list)),
        E::FunctionCall(Function::Now, arguments) if arguments.is_empty() => match rewrite.now {
            Some(now) => E::Literal(now.clone()),
            None => E::FunctionCall(Function::Now, arguments),
        },
        E::FunctionCall(function, arguments) => {
            let arguments = all(arguments);
            let arguments = match &function {
                Function::Custom(name) => (rewrite.call)(name, arguments),
                _ => arguments,
            };
            E::FunctionCall(function, arguments)
        }
    }
}

// The restrictions on queries that run with pre-bound variables.

fn misplaced_path() -> QueryError {
    QueryError::invalid("$PATH may only be used as the predicate of a triple pattern")
}

/// What a query from a shapes graph is checked against.
struct Limits<'a> {
    /// The variables that may be pre-bound when the query runs.
    prebound: &'a [&'a str],
    /// The functions the shapes graph declares.
    declared: &'a Declared,
    /// True if `$PATH` stands for the path of a property shape.
    path: bool,
    /// True if the query runs with pre-bound variables, which rules out
    /// `MINUS`.
    prebinding: bool,
}

fn check_variable(variable: &Variable, limits: &Limits<'_>) -> Checked {
    if limits.path && variable.as_str() == PATH {
        return Err(misplaced_path());
    }
    Ok(())
}

/// A subject or object: `$PATH` must not appear in it, at any depth.
fn check_term(term: &TermPattern, limits: &Limits<'_>) -> Checked {
    match term {
        TermPattern::Variable(variable) => check_variable(variable, limits),
        TermPattern::Triple(triple) => {
            if limits.path && is_path_variable(&triple.predicate) {
                return Err(misplaced_path());
            }
            check_term(&triple.subject, limits)?;
            check_term(&triple.object, limits)
        }
        _ => Ok(()),
    }
}

fn check_pattern(pattern: &GraphPattern, limits: &Limits<'_>) -> Checked {
    use GraphPattern as P;
    let is_prebound = |variable: &Variable| limits.prebound.contains(&variable.as_str());
    let assigned = |variable: &Variable| -> Checked {
        check_variable(variable, limits)?;
        if is_prebound(variable) {
            return Err(QueryError::invalid(format!(
                "the pre-bound variable ${} must not be assigned with AS",
                variable.as_str()
            )));
        }
        Ok(())
    };
    match pattern {
        P::Bgp { patterns } => {
            for triple in patterns {
                check_term(&triple.subject, limits)?;
                check_term(&triple.object, limits)?;
            }
            Ok(())
        }
        P::Path {
            subject, object, ..
        } => {
            check_term(subject, limits)?;
            check_term(object, limits)
        }
        P::Minus { .. } if limits.prebinding => Err(QueryError::invalid(
            "MINUS is not allowed in a query with pre-bound variables",
        )),
        P::Minus { left, right } => {
            check_pattern(left, limits)?;
            check_pattern(right, limits)
        }
        // SHACL lets a processor refuse SERVICE, and requires a failure then.
        P::Service { .. } => Err(QueryError::invalid("SERVICE is not supported")),
        P::Values { variables, .. } => {
            for variable in variables {
                check_variable(variable, limits)?;
                if is_prebound(variable) {
                    return Err(QueryError::invalid(format!(
                        "VALUES must not mention the pre-bound variable ${}",
                        variable.as_str()
                    )));
                }
            }
            Ok(())
        }
        P::Graph { name, inner } => {
            if limits.path && is_path_variable(name) {
                return Err(misplaced_path());
            }
            check_pattern(inner, limits)
        }
        P::Join { left, right } | P::Union { left, right } | P::Lateral { left, right } => {
            check_pattern(left, limits)?;
            check_pattern(right, limits)
        }
        P::LeftJoin {
            left,
            right,
            expression,
        } => {
            check_pattern(left, limits)?;
            check_pattern(right, limits)?;
            match expression {
                Some(expression) => check_expression(expression, limits),
                None => Ok(()),
            }
        }
        P::Filter { expr, inner } => {
            check_expression(expr, limits)?;
            check_pattern(inner, limits)
        }
        P::Extend {
            inner,
            variable,
            expression,
        } => {
            assigned(variable)?;
            check_expression(expression, limits)?;
            check_pattern(inner, limits)
        }
        P::OrderBy { inner, expression } => {
            for order in expression {
                let (OrderExpression::Asc(e) | OrderExpression::Desc(e)) = order;
                check_expression(e, limits)?;
            }
            check_pattern(inner, limits)
        }
        P::Project { inner, .. }
        | P::Distinct { inner }
        | P::Reduced { inner }
        | P::Slice { inner, .. } => check_pattern(inner, limits),
        P::Group {
            inner,
            variables,
            aggregates,
        } => {
            for variable in variables {
                check_variable(variable, limits)?;
            }
            for (variable, aggregate) in aggregates {
                assigned(variable)?;
                if let AggregateExpression::FunctionCall { expr, .. } = aggregate {
                    check_expression(expr, limits)?;
                }
            }
            check_pattern(inner, limits)
        }
    }
}

fn check_expression(expression: &Expression, limits: &Limits<'_>) -> Checked {
    use Expression as E;
    let check = |e: &E| check_expression(e, limits);
    match expression {
        E::NamedNode(_) | E::Literal(_) => Ok(()),
        E::Variable(variable) | E::Bound(variable) => check_variable(variable, limits),
        E::Exists(pattern) => check_pattern(pattern, limits),
        E::Or(l, r)
        | E::And(l, r)
        | E::Equal(l, r)
        | E::SameTerm(l, r)
        | E::Greater(l, r)
        | E::GreaterOrEqual(l, r)
        | E::Less(l, r)
        | E::LessOrEqual(l, r)
        | E::Add(l, r)
        | E::Subtract(l, r)
        | E::Multiply(l, r)
        | E::Divide(l, r) => {
            check(l)?;
            check(r)
        }
        E::In(l, list) => {
            check(l)?;
            list.iter().try_for_each(check)
        }
        E::UnaryPlus(e) | E::UnaryMinus(e) | E::Not(e) => check(e),
        E::If(c, t, e) => {
            check(c)?;
            check(t)?;
            check(e)
        }
        E::FunctionCall(Function::Custom(name), _)
            if !CASTS.contains(&name.as_str()) && !limits.declared.contains_key(name.as_str()) =>
        {
            Err(QueryError::unsupported(format!(
                "the function <{}> is not available: it is neither built in nor declared in the shapes graph as a list parameter function with a sh:bodyExpression",
                name.as_str()
            )))
        }
        E::Coalesce(list) | E::FunctionCall(_, list) => list.iter().try_for_each(check),
    }
}

/// Collects the variables a pattern assigns with `AS` or `VALUES`.
fn assigned_variables(pattern: &GraphPattern, found: &mut Vec<String>) {
    use GraphPattern as P;
    fn add(variable: &Variable, found: &mut Vec<String>) {
        if !found.iter().any(|name| name == variable.as_str()) {
            found.push(variable.as_str().to_owned());
        }
    }
    match pattern {
        P::Bgp { .. } | P::Path { .. } => {}
        P::Values { variables, .. } => variables.iter().for_each(|v| add(v, found)),
        P::Extend {
            inner,
            variable,
            expression,
        } => {
            add(variable, found);
            assigned_in_expression(expression, found);
            assigned_variables(inner, found);
        }
        P::Group {
            inner, aggregates, ..
        } => {
            for (variable, aggregate) in aggregates {
                add(variable, found);
                if let AggregateExpression::FunctionCall { expr, .. } = aggregate {
                    assigned_in_expression(expr, found);
                }
            }
            assigned_variables(inner, found);
        }
        P::Join { left, right }
        | P::Union { left, right }
        | P::Lateral { left, right }
        | P::Minus { left, right } => {
            assigned_variables(left, found);
            assigned_variables(right, found);
        }
        P::LeftJoin {
            left,
            right,
            expression,
        } => {
            assigned_variables(left, found);
            assigned_variables(right, found);
            if let Some(expression) = expression {
                assigned_in_expression(expression, found);
            }
        }
        P::Filter { expr, inner } => {
            assigned_in_expression(expr, found);
            assigned_variables(inner, found);
        }
        P::OrderBy { inner, expression } => {
            for order in expression {
                let (OrderExpression::Asc(e) | OrderExpression::Desc(e)) = order;
                assigned_in_expression(e, found);
            }
            assigned_variables(inner, found);
        }
        P::Graph { inner, .. }
        | P::Project { inner, .. }
        | P::Distinct { inner }
        | P::Reduced { inner }
        | P::Slice { inner, .. }
        | P::Service { inner, .. } => assigned_variables(inner, found),
    }
}

/// The assignments inside the `EXISTS` patterns of an expression.
fn assigned_in_expression(expression: &Expression, found: &mut Vec<String>) {
    use Expression as E;
    match expression {
        E::NamedNode(_) | E::Literal(_) | E::Variable(_) | E::Bound(_) => {}
        E::Exists(pattern) => assigned_variables(pattern, found),
        E::Or(l, r)
        | E::And(l, r)
        | E::Equal(l, r)
        | E::SameTerm(l, r)
        | E::Greater(l, r)
        | E::GreaterOrEqual(l, r)
        | E::Less(l, r)
        | E::LessOrEqual(l, r)
        | E::Add(l, r)
        | E::Subtract(l, r)
        | E::Multiply(l, r)
        | E::Divide(l, r) => {
            assigned_in_expression(l, found);
            assigned_in_expression(r, found);
        }
        E::In(l, list) => {
            assigned_in_expression(l, found);
            for e in list {
                assigned_in_expression(e, found);
            }
        }
        E::UnaryPlus(e) | E::UnaryMinus(e) | E::Not(e) => assigned_in_expression(e, found),
        E::If(c, t, e) => {
            assigned_in_expression(c, found);
            assigned_in_expression(t, found);
            assigned_in_expression(e, found);
        }
        E::Coalesce(list) | E::FunctionCall(_, list) => {
            for e in list {
                assigned_in_expression(e, found);
            }
        }
    }
}

// The evaluator, and the queries the engine builds itself.

/// What the queries of rules see besides the data graph.
#[derive(Clone, Debug, Default)]
pub(crate) struct RuleScope {
    /// The base graph: the data graph without the inferred triples, which a
    /// query reads as the named graph `urn:graph:base`.
    pub base: Option<Graph>,
    /// The value of `NOW()`, which is the same in every rule while a rule
    /// set is executed.
    pub now: Option<Literal>,
}

impl RuleScope {
    /// The scope for one execution of a rule set over `base`.
    pub fn new(base: &Graph) -> Self {
        Self {
            base: Some(base.clone()),
            now: now(),
        }
    }
}

/// The current time as the evaluator reports it.
fn now() -> Option<Literal> {
    let variable = Variable::new_unchecked("now");
    let pattern = GraphPattern::Extend {
        inner: Box::default(),
        variable: variable.clone(),
        expression: Expression::FunctionCall(Function::Now, Vec::new()),
    };
    let column = Engine::new(Vec::new(), RuleScope::default())
        .column(&Graph::new(), pattern, &variable)
        .ok()?;
    match column.into_iter().next().flatten() {
        Some(Term::Literal(now)) => Some(now),
        _ => None,
    }
}

/// Runs queries, with the functions a shapes graph declares.
pub(crate) struct Engine {
    evaluator: QueryEvaluator,
    /// The named graph `urn:graph:base`, while rules are executed.
    base: Option<Graph>,
    /// What `NOW()` is replaced by, while rules are executed.
    now: Option<Literal>,
}

impl Engine {
    /// An engine that knows the given functions besides the built-in ones.
    pub fn new(functions: Vec<(NamedNode, CustomFunction)>, scope: RuleScope) -> Self {
        let mut evaluator = QueryEvaluator::new();
        for (name, function) in functions {
            evaluator = evaluator.with_custom_function(name, move |arguments: &[Term]| {
                let mut values = Vec::with_capacity(arguments.len());
                for argument in arguments {
                    values.push(match argument {
                        // A blank node cannot be passed to a declared function.
                        Term::BlankNode(_) => return None,
                        Term::NamedNode(iri) if iri.as_str() == UNBOUND => None,
                        other => Some(other.clone()),
                    });
                }
                function(&values)
            });
        }
        Self {
            evaluator,
            base: scope.base,
            now: scope.now,
        }
    }

    fn execute<'a>(
        &'a self,
        data: &'a Graph,
        query: &spargebra::Query,
    ) -> Result<QueryResults<'a>, String> {
        self.evaluator
            .prepare(query)
            .execute(data.query_dataset(self.base.as_ref()))
            .map_err(|e| e.to_string())
    }

    /// The bindings of `variable` in the solutions of a query that projects
    /// `variable` from `pattern`; `None` where a solution leaves it unbound.
    fn column(
        &self,
        data: &Graph,
        pattern: GraphPattern,
        variable: &Variable,
    ) -> Result<Vec<Option<Term>>, String> {
        let query = spargebra::Query::Select {
            dataset: None,
            pattern: GraphPattern::Project {
                inner: Box::new(pattern),
                variables: vec![variable.clone()],
            },
            base_iri: None,
        };
        let QueryResults::Solutions(solutions) = self.execute(data, &query)? else {
            return Err("the query is not a SELECT query".to_owned());
        };
        let mut column = Vec::new();
        for solution in solutions {
            let solution = solution.map_err(|e| e.to_string())?;
            column.push(solution.get(variable.as_str()).cloned());
        }
        Ok(column)
    }

    /// Applies a SPARQL function. An argument without a value is unbound.
    /// `Ok(None)` means the function produced an error.
    pub fn call(
        &self,
        data: &Graph,
        function: &SparqlFunction,
        arguments: &[Option<&Term>],
    ) -> Result<Option<Term>, String> {
        let result = Variable::new_unchecked("result");
        let row: Vec<Option<GroundTerm>> = arguments
            .iter()
            .map(|argument| argument.map(ground))
            .collect();
        let pattern = GraphPattern::Extend {
            inner: Box::new(table(function.variables.clone(), vec![row])),
            variable: result.clone(),
            expression: function.expression.clone(),
        };
        Ok(self
            .column(data, pattern, &result)?
            .into_iter()
            .next()
            .flatten())
    }

    /// The SPARQL aggregate of a list of nodes. `Ok(None)` means the
    /// aggregate produced an error.
    pub fn aggregate(
        &self,
        data: &Graph,
        aggregate: Aggregate,
        values: &[Term],
    ) -> Result<Option<Term>, String> {
        let value = Variable::new_unchecked("value");
        let result = Variable::new_unchecked("result");
        let rows = values.iter().map(|v| vec![Some(ground(v))]).collect();
        let pattern = GraphPattern::Group {
            inner: Box::new(table(vec![value.clone()], rows)),
            variables: Vec::new(),
            aggregates: vec![(
                result.clone(),
                AggregateExpression::FunctionCall {
                    name: match aggregate {
                        Aggregate::Min => AggregateFunction::Min,
                        Aggregate::Max => AggregateFunction::Max,
                        Aggregate::Sum => AggregateFunction::Sum,
                    },
                    expr: Expression::Variable(value),
                    distinct: false,
                },
            )],
        };
        Ok(self
            .column(data, pattern, &result)?
            .into_iter()
            .next()
            .flatten())
    }

    /// The positions of `keys` in the order of SPARQL's `ORDER BY`, where a
    /// missing key comes first. Equal keys keep their relative order.
    pub fn order(&self, data: &Graph, keys: &[Option<Term>]) -> Result<Vec<usize>, String> {
        let key = Variable::new_unchecked("key");
        let position = Variable::new_unchecked("position");
        let rows = keys
            .iter()
            .enumerate()
            .map(|(index, k)| {
                vec![
                    k.as_ref().map(ground),
                    Some(GroundTerm::Literal(Literal::new_typed_literal(
                        index.to_string(),
                        named(xsd::INTEGER),
                    ))),
                ]
            })
            .collect();
        let pattern = GraphPattern::OrderBy {
            inner: Box::new(table(vec![key.clone(), position.clone()], rows)),
            expression: vec![
                OrderExpression::Asc(Expression::Variable(key)),
                OrderExpression::Asc(Expression::Variable(position.clone())),
            ],
        };
        let order: Option<Vec<usize>> = self
            .column(data, pattern, &position)?
            .into_iter()
            .map(|term| match term {
                Some(Term::Literal(literal)) => literal.value().parse().ok(),
                _ => None,
            })
            .collect();
        match order {
            Some(order) if order.len() == keys.len() => Ok(order),
            _ => Err("ordering did not return every position".to_owned()),
        }
    }
}

/// A table of constants as a pattern. Without variables it is the pattern
/// with one empty solution.
fn table(variables: Vec<Variable>, rows: Vec<Vec<Option<GroundTerm>>>) -> GraphPattern {
    if variables.is_empty() {
        return GraphPattern::default();
    }
    GraphPattern::Values {
        variables,
        bindings: rows,
    }
}

/// The aggregates that node expressions take from SPARQL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Aggregate {
    Min,
    Max,
    Sum,
}

/// One of the SPARQL functions and operators that node expressions can
/// call, such as `sparql:concat`, for a given number of arguments.
#[derive(Clone, Debug)]
pub(crate) struct SparqlFunction {
    /// The local name in the `sparql:` namespace.
    pub name: String,
    /// The function applied to the variables that stand for its arguments.
    expression: Expression,
    variables: Vec<Variable>,
    /// True for the functions that are applied even when an argument has no
    /// value or is in error: `bound`, `coalesce`, `if` and the two logical
    /// connectives.
    pub handles_unbound: bool,
}

impl SparqlFunction {
    /// The function with the local name `name` in the `sparql:` namespace,
    /// called with `arity` arguments.
    pub fn new(name: &str, arity: usize) -> Result<Self, String> {
        use Expression as E;
        use Function as F;
        let variables: Vec<Variable> = (0..arity)
            .map(|index| Variable::new_unchecked(format!("a{index}")))
            .collect();
        let argument = |index: usize| E::Variable(variables[index].clone());
        let arguments = || -> Vec<E> { variables.iter().cloned().map(E::Variable).collect() };
        let boxed = |index: usize| Box::new(argument(index));
        // The numbers of arguments the function accepts.
        let expects = |range: std::ops::RangeInclusive<usize>| -> Result<(), String> {
            if range.contains(&arity) {
                return Ok(());
            }
            let expected = if range.start() == range.end() {
                range.start().to_string()
            } else if *range.end() == usize::MAX {
                format!("at least {}", range.start())
            } else {
                format!("{} to {}", range.start(), range.end())
            };
            Err(format!(
                "sparql:{name} takes {expected} arguments, not {arity}"
            ))
        };
        type Binary = fn(Box<E>, Box<E>) -> E;
        let binary: Option<Binary> = match name {
            "plus" => Some(E::Add),
            "subtract" => Some(E::Subtract),
            "multiply" => Some(E::Multiply),
            "divide" => Some(E::Divide),
            // sameValue is what `=` does for terms of the same kind.
            "equals" | "sameValue" => Some(E::Equal),
            "greater-than" => Some(E::Greater),
            "less-than" => Some(E::Less),
            "greater-than-or-equal" => Some(E::GreaterOrEqual),
            "less-than-or-equal" => Some(E::LessOrEqual),
            "logical-or" => Some(E::Or),
            "logical-and" => Some(E::And),
            "sameTerm" => Some(E::SameTerm),
            _ => None,
        };
        let handles_unbound = matches!(
            name,
            "bound" | "coalesce" | "if" | "logical-and" | "logical-or"
        );
        let expression = if let Some(binary) = binary {
            expects(2..=2)?;
            binary(boxed(0), boxed(1))
        } else {
            match name {
                "not-equals" => {
                    expects(2..=2)?;
                    E::Not(Box::new(E::Equal(boxed(0), boxed(1))))
                }
                "unary-minus" => {
                    expects(1..=1)?;
                    E::UnaryMinus(boxed(0))
                }
                "unary-plus" => {
                    expects(1..=1)?;
                    E::UnaryPlus(boxed(0))
                }
                "logical-not" => {
                    expects(1..=1)?;
                    E::Not(boxed(0))
                }
                "bound" => {
                    expects(1..=1)?;
                    E::Bound(variables[0].clone())
                }
                "if" => {
                    expects(3..=3)?;
                    E::If(boxed(0), boxed(1), boxed(2))
                }
                "coalesce" => E::Coalesce(arguments()),
                _ => {
                    let (function, range) = match name {
                        "isIRI" | "isURI" => (F::IsIri, 1..=1),
                        "isBlank" => (F::IsBlank, 1..=1),
                        "isLiteral" => (F::IsLiteral, 1..=1),
                        "isNumeric" => (F::IsNumeric, 1..=1),
                        "isTriple" => (F::IsTriple, 1..=1),
                        "str" => (F::Str, 1..=1),
                        "lang" => (F::Lang, 1..=1),
                        "langdir" => (F::LangDir, 1..=1),
                        "hasLang" => (F::HasLang, 1..=1),
                        "hasLangdir" => (F::HasLangDir, 1..=1),
                        "datatype" => (F::Datatype, 1..=1),
                        "iri" | "uri" => (F::Iri, 1..=1),
                        "bnode" => (F::BNode, 0..=1),
                        "strdt" => (F::StrDt, 2..=2),
                        "strlang" => (F::StrLang, 2..=2),
                        "strlangdir" => (F::StrLangDir, 3..=3),
                        "uuid" => (F::Uuid, 0..=0),
                        "struuid" => (F::StrUuid, 0..=0),
                        "strlen" => (F::StrLen, 1..=1),
                        "substr" => (F::SubStr, 2..=3),
                        "ucase" => (F::UCase, 1..=1),
                        "lcase" => (F::LCase, 1..=1),
                        "strstarts" => (F::StrStarts, 2..=2),
                        "strends" => (F::StrEnds, 2..=2),
                        "contains" => (F::Contains, 2..=2),
                        "strbefore" => (F::StrBefore, 2..=2),
                        "strafter" => (F::StrAfter, 2..=2),
                        "concat" => (F::Concat, 0..=usize::MAX),
                        "langMatches" => (F::LangMatches, 2..=2),
                        "regex" => (F::Regex, 2..=3),
                        "replace" => (F::Replace, 3..=4),
                        "encode-for-uri" => (F::EncodeForUri, 1..=1),
                        "abs" => (F::Abs, 1..=1),
                        "round" => (F::Round, 1..=1),
                        "ceil" => (F::Ceil, 1..=1),
                        "floor" => (F::Floor, 1..=1),
                        "rand" => (F::Rand, 0..=0),
                        "now" => (F::Now, 0..=0),
                        "year" => (F::Year, 1..=1),
                        "month" => (F::Month, 1..=1),
                        "day" => (F::Day, 1..=1),
                        "hours" => (F::Hours, 1..=1),
                        "minutes" => (F::Minutes, 1..=1),
                        "seconds" => (F::Seconds, 1..=1),
                        "timezone" => (F::Timezone, 1..=1),
                        "tz" => (F::Tz, 1..=1),
                        "triple" => (F::Triple, 3..=3),
                        "subject" => (F::Subject, 1..=1),
                        "predicate" => (F::Predicate, 1..=1),
                        "object" => (F::Object, 1..=1),
                        "md5" => (F::Md5, 1..=1),
                        "sha1" => (F::Sha1, 1..=1),
                        "sha256" => (F::Sha256, 1..=1),
                        "sha384" => (F::Sha384, 1..=1),
                        "sha512" => (F::Sha512, 1..=1),
                        _ => return Err(format!("sparql:{name} is not a SPARQL function")),
                    };
                    expects(range)?;
                    E::FunctionCall(function, arguments())
                }
            }
        };
        Ok(Self {
            name: name.to_owned(),
            expression,
            variables,
            handles_unbound,
        })
    }
}

// SPARQL-RL: the body of a rule as a query.

/// The body of a SPARQL-RL rule as a query whose solutions are the
/// solution sequence of the body, restricted to the variables of the head.
///
/// The rule elements become algebra one after the other, each applied to
/// the pattern built so far, which is how the specification evaluates them:
/// a triple pattern is a join, `FILTER` a filter, `NOT` a filter on the
/// absence of a pattern, `SET` an extension that drops the solutions where
/// the expression is an error, and `GROUP` a grouping that is evaluated for
/// each solution with only the group keys in place.
#[derive(Clone, Debug)]
pub(crate) struct RuleQuery {
    query: spargebra::Query,
}

/// The variable that a blank node of a rule body stands for. No variable of
/// a rule can have this name: a dot is not part of a variable name.
fn blank_variable(id: usize) -> Variable {
    Variable::new_unchecked(format!("bnode.{id}"))
}

fn rule_variable(name: &str) -> Variable {
    Variable::new_unchecked(name)
}

fn node_pattern(node: &ast::Node) -> TermPattern {
    match node {
        ast::Node::Iri(iri) => TermPattern::NamedNode(iri.clone()),
        ast::Node::Literal(literal) => TermPattern::Literal(literal.clone()),
        ast::Node::Blank(id) => TermPattern::Variable(blank_variable(*id)),
        ast::Node::Var(name) => TermPattern::Variable(rule_variable(name)),
        ast::Node::Triple(triple) => TermPattern::Triple(Box::new(triple_pattern(triple))),
    }
}

fn triple_pattern(triple: &ast::TripleNode) -> TriplePattern {
    TriplePattern {
        subject: node_pattern(&triple.subject),
        predicate: match &triple.predicate {
            ast::Node::Iri(iri) => NamedNodePattern::NamedNode(iri.clone()),
            ast::Node::Var(name) => NamedNodePattern::Variable(rule_variable(name)),
            ast::Node::Blank(id) => NamedNodePattern::Variable(blank_variable(*id)),
            // The grammar has neither as a predicate; this one matches nothing.
            ast::Node::Literal(_) | ast::Node::Triple(_) => {
                NamedNodePattern::NamedNode(named(UNBOUND))
            }
        },
        object: node_pattern(&triple.object),
    }
}

/// What the translation of a rule needs to know throughout.
struct RuleTranslation<'a> {
    /// What `NOW()` is replaced by.
    now: Option<&'a Literal>,
}

impl RuleTranslation<'_> {
    fn expression(&self, expression: &ast::Expr) -> Result<Expression, QueryError> {
        use Expression as E;
        use ast::{Binary as O, BuiltIn as B};
        let all = |list: &[ast::Expr]| -> Result<Vec<E>, QueryError> {
            list.iter().map(|e| self.expression(e)).collect()
        };
        Ok(match expression {
            ast::Expr::Iri(iri) => E::NamedNode(iri.clone()),
            ast::Expr::Literal(literal) => E::Literal(literal.clone()),
            ast::Expr::Var(name) => E::Variable(rule_variable(name)),
            ast::Expr::In(negated, operand, list) => {
                let within = E::In(Box::new(self.expression(operand)?), all(list)?);
                if *negated {
                    E::Not(Box::new(within))
                } else {
                    within
                }
            }
            ast::Expr::Unary(operator, operand) => {
                let operand = Box::new(self.expression(operand)?);
                match operator {
                    ast::Unary::Not => E::Not(operand),
                    ast::Unary::Plus => E::UnaryPlus(operand),
                    ast::Unary::Minus => E::UnaryMinus(operand),
                }
            }
            ast::Expr::Binary(operator, left, right) => {
                let left = Box::new(self.expression(left)?);
                let right = Box::new(self.expression(right)?);
                match operator {
                    O::Or => E::Or(left, right),
                    O::And => E::And(left, right),
                    O::Equal => E::Equal(left, right),
                    O::NotEqual => E::Not(Box::new(E::Equal(left, right))),
                    O::Less => E::Less(left, right),
                    O::Greater => E::Greater(left, right),
                    O::LessOrEqual => E::LessOrEqual(left, right),
                    O::GreaterOrEqual => E::GreaterOrEqual(left, right),
                    O::Add => E::Add(left, right),
                    O::Subtract => E::Subtract(left, right),
                    O::Multiply => E::Multiply(left, right),
                    O::Divide => E::Divide(left, right),
                }
            }
            ast::Expr::Function(name, arguments) => {
                if !CASTS.contains(&name.as_str()) {
                    return Err(QueryError::unsupported(format!(
                        "the function <{}> is not available: the functions that are called by an IRI are the casts to the XSD datatypes",
                        name.as_str()
                    )));
                }
                E::FunctionCall(Function::Custom(name.clone()), all(arguments)?)
            }
            ast::Expr::Call(function, arguments) => {
                let arguments = all(arguments)?;
                let function = match function {
                    B::Now => match self.now {
                        Some(now) => return Ok(E::Literal(now.clone())),
                        None => Function::Now,
                    },
                    B::If => {
                        let Ok([condition, then, otherwise]) = <[E; 3]>::try_from(arguments) else {
                            return Err(QueryError::invalid("IF takes three arguments"));
                        };
                        return Ok(E::If(
                            Box::new(condition),
                            Box::new(then),
                            Box::new(otherwise),
                        ));
                    }
                    B::SameTerm => {
                        let Ok([left, right]) = <[E; 2]>::try_from(arguments) else {
                            return Err(QueryError::invalid("sameTerm takes two arguments"));
                        };
                        return Ok(E::SameTerm(Box::new(left), Box::new(right)));
                    }
                    B::Str => Function::Str,
                    B::Lang => Function::Lang,
                    B::LangMatches => Function::LangMatches,
                    B::LangDir => Function::LangDir,
                    B::Datatype => Function::Datatype,
                    B::Iri => Function::Iri,
                    B::BNode => Function::BNode,
                    B::Abs => Function::Abs,
                    B::Ceil => Function::Ceil,
                    B::Floor => Function::Floor,
                    B::Round => Function::Round,
                    B::Concat => Function::Concat,
                    B::SubStr => Function::SubStr,
                    B::StrLen => Function::StrLen,
                    B::Replace => Function::Replace,
                    B::UCase => Function::UCase,
                    B::LCase => Function::LCase,
                    B::EncodeForUri => Function::EncodeForUri,
                    B::Contains => Function::Contains,
                    B::StrStarts => Function::StrStarts,
                    B::StrEnds => Function::StrEnds,
                    B::StrBefore => Function::StrBefore,
                    B::StrAfter => Function::StrAfter,
                    B::Year => Function::Year,
                    B::Month => Function::Month,
                    B::Day => Function::Day,
                    B::Hours => Function::Hours,
                    B::Minutes => Function::Minutes,
                    B::Seconds => Function::Seconds,
                    B::Timezone => Function::Timezone,
                    B::Tz => Function::Tz,
                    B::Uuid => Function::Uuid,
                    B::StrUuid => Function::StrUuid,
                    B::StrLang => Function::StrLang,
                    B::StrLangDir => Function::StrLangDir,
                    B::StrDt => Function::StrDt,
                    B::IsIri => Function::IsIri,
                    B::IsBlank => Function::IsBlank,
                    B::IsLiteral => Function::IsLiteral,
                    B::IsNumeric => Function::IsNumeric,
                    B::HasLang => Function::HasLang,
                    B::HasLangDir => Function::HasLangDir,
                    B::Regex => Function::Regex,
                    B::IsTriple => Function::IsTriple,
                    B::Triple => Function::Triple,
                    B::Subject => Function::Subject,
                    B::Predicate => Function::Predicate,
                    B::Object => Function::Object,
                };
                E::FunctionCall(function, arguments)
            }
        })
    }

    /// The pattern for a sequence of rule elements that is evaluated after
    /// `current`. With `ground`, triple patterns match the base graph.
    fn elements(
        &self,
        elements: &[ast::Element],
        mut current: GraphPattern,
        ground: bool,
    ) -> Result<GraphPattern, QueryError> {
        let empty = |pattern: &GraphPattern| matches!(pattern, GraphPattern::Bgp { patterns } if patterns.is_empty());
        let mut pending: Vec<TriplePattern> = Vec::new();
        // Joins the triple patterns read so far to the pattern.
        let flush = |pending: &mut Vec<TriplePattern>, current: GraphPattern| {
            if pending.is_empty() {
                return current;
            }
            let mut matched = GraphPattern::Bgp {
                patterns: std::mem::take(pending),
            };
            if ground {
                matched = GraphPattern::Graph {
                    name: NamedNodePattern::NamedNode(named(BASE_GRAPH)),
                    inner: Box::new(matched),
                };
            }
            if empty(&current) {
                matched
            } else {
                GraphPattern::Join {
                    left: Box::new(current),
                    right: Box::new(matched),
                }
            }
        };
        for element in elements {
            if let ast::Element::Triple(triple) = element {
                pending.push(triple_pattern(triple));
                continue;
            }
            current = flush(&mut pending, current);
            current = match element {
                ast::Element::Triple(_) => current,
                ast::Element::Filter(expression) => GraphPattern::Filter {
                    expr: self.expression(expression)?,
                    inner: Box::new(current),
                },
                ast::Element::Not {
                    ground: on_base,
                    inner,
                } => {
                    let absent =
                        self.elements(inner, GraphPattern::default(), ground || *on_base)?;
                    GraphPattern::Filter {
                        expr: Expression::Not(Box::new(Expression::Exists(Box::new(absent)))),
                        inner: Box::new(current),
                    }
                }
                ast::Element::Set {
                    variable,
                    expression,
                } => {
                    let variable = rule_variable(variable);
                    // An error in the expression drops the solution.
                    GraphPattern::Filter {
                        expr: Expression::Bound(variable.clone()),
                        inner: Box::new(GraphPattern::Extend {
                            inner: Box::new(current),
                            variable,
                            expression: self.expression(expression)?,
                        }),
                    }
                }
                ast::Element::Group {
                    keys,
                    pattern,
                    aggregates,
                } => {
                    let keys: Vec<Variable> = keys.iter().map(|key| rule_variable(key)).collect();
                    let mut visible = keys.clone();
                    let mut assigned = Vec::new();
                    for (variable, aggregate) in aggregates {
                        let variable = rule_variable(variable);
                        visible.push(variable.clone());
                        assigned.push((variable, aggregate_expression(aggregate)));
                    }
                    let mut grouped = GraphPattern::Group {
                        inner: Box::new(self.elements(pattern, GraphPattern::default(), ground)?),
                        variables: keys,
                        aggregates: assigned.clone(),
                    };
                    // An error in an aggregation drops the group.
                    let complete = assigned
                        .iter()
                        .map(|(variable, _)| Expression::Bound(variable.clone()))
                        .reduce(|all, bound| Expression::And(Box::new(all), Box::new(bound)));
                    if let Some(complete) = complete {
                        grouped = GraphPattern::Filter {
                            expr: complete,
                            inner: Box::new(grouped),
                        };
                    }
                    // The projection is what makes the group pattern see
                    // the group keys of a solution and nothing else of it.
                    GraphPattern::Lateral {
                        left: Box::new(current),
                        right: Box::new(GraphPattern::Project {
                            inner: Box::new(grouped),
                            variables: visible,
                        }),
                    }
                }
            };
        }
        Ok(flush(&mut pending, current))
    }
}

fn aggregate_expression(aggregate: &ast::Aggregate) -> AggregateExpression {
    let Some(argument) = &aggregate.argument else {
        return AggregateExpression::CountSolutions {
            distinct: aggregate.distinct,
        };
    };
    AggregateExpression::FunctionCall {
        name: match aggregate.name {
            ast::AggregateName::Count => AggregateFunction::Count,
            ast::AggregateName::Min => AggregateFunction::Min,
            ast::AggregateName::Max => AggregateFunction::Max,
            ast::AggregateName::Sum => AggregateFunction::Sum,
        },
        expr: Expression::Variable(rule_variable(argument)),
        distinct: aggregate.distinct,
    }
}

impl RuleQuery {
    /// The query for the body of a rule. `scope` gives the value of `NOW()`.
    pub fn new(rule: &ast::Rule, scope: &RuleScope) -> Result<Self, QueryError> {
        let translation = RuleTranslation {
            now: scope.now.as_ref(),
        };
        let body = translation.elements(&rule.body, GraphPattern::default(), rule.ground)?;
        let mut variables: Vec<Variable> = Vec::new();
        let mut fresh_nodes = false;
        for template in &rule.head {
            template.visit(&mut |node| match node {
                ast::Node::Var(name) => {
                    let variable = rule_variable(name);
                    if !variables.contains(&variable) {
                        variables.push(variable);
                    }
                }
                _ => fresh_nodes = true,
            });
        }
        let mut pattern = GraphPattern::Project {
            inner: Box::new(body),
            variables,
        };
        // Every solution gets its own blank nodes, so equal solutions only
        // count as one where the head has no blank node.
        if !fresh_nodes {
            pattern = GraphPattern::Distinct {
                inner: Box::new(pattern),
            };
        }
        Ok(Self {
            query: spargebra::Query::Select {
                dataset: None,
                pattern,
                base_iri: None,
            },
        })
    }

    /// The solutions of the body over `data`, which is the evaluation
    /// graph; the base graph is the one of the engine's scope.
    pub fn solutions(&self, engine: &Engine, data: &Graph) -> Result<Vec<Solution>, String> {
        let QueryResults::Solutions(solutions) = engine.execute(data, &self.query)? else {
            return Err("the query is not a SELECT query".to_owned());
        };
        let mut rows = Vec::new();
        for solution in solutions {
            let solution = solution.map_err(|e| e.to_string())?;
            rows.push(Solution(
                solution
                    .iter()
                    .map(|(variable, term)| (variable.as_str().to_owned(), term.clone()))
                    .collect(),
            ));
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::parse_turtle;
    use crate::rdf::named;

    const EX: &str = "http://ex/";

    fn data() -> Graph {
        parse_turtle(
            "@prefix ex: <http://ex/> .
             ex:a ex:p 1 ; ex:q ex:b .
             ex:b ex:q ex:c .
             ex:holder ex:has _:x , _:y .
             _:x ex:p 2 .
             ex:s ex:about <<( ex:a ex:p 1 )>> .",
            None,
        )
        .unwrap()
    }

    fn ex(local: &str) -> Term {
        named(&format!("{EX}{local}")).into()
    }

    fn select(text: &str) -> Query {
        let prefixes = [("ex".to_owned(), EX.to_owned())];
        Query::parse(text, &prefixes, Form::Select, &["this"], &Declared::new()).unwrap()
    }

    fn rows(query: &Query, data: &Graph, this: &Term) -> Vec<Solution> {
        query
            .select(
                &Engine::new(Vec::new(), RuleScope::default()),
                data,
                &[("this", this)],
            )
            .unwrap()
    }

    /// The two blank nodes of the data: the one with `ex:p` and the one without.
    fn blanks(data: &Graph) -> (Term, Term) {
        let mut with = None;
        let mut without = None;
        for node in data.objects(&ex("holder"), "http://ex/has") {
            if data.objects(&node, "http://ex/p").is_empty() {
                without = Some(node);
            } else {
                with = Some(node);
            }
        }
        (with.unwrap(), without.unwrap())
    }

    #[test]
    fn prebinds_in_filters_binds_and_nested_groups() {
        let data = data();
        for text in [
            "SELECT $this WHERE { FILTER ($this = ex:a) }",
            "SELECT $this WHERE { { FILTER (false) } UNION { FILTER ($this = ex:a) } }",
            "SELECT $this WHERE { { { FILTER ($this = ex:a) } FILTER bound($this) } FILTER (true) }",
            "SELECT $this WHERE { BIND ($this AS ?that) FILTER (?that = ex:a) }",
            "SELECT $this WHERE { { FILTER (bound($this)) } $this ex:p 1 . FILTER (bound($this)) }",
            "SELECT $this WHERE { { SELECT $this WHERE { FILTER ($this = ex:a) } } }",
            "SELECT $this WHERE { { SELECT ?local WHERE { $this ex:p ?local } } }",
            "SELECT $this WHERE { FILTER EXISTS { $this ex:p ?v } }",
        ] {
            let query = select(text);
            assert_eq!(rows(&query, &data, &ex("a")).len(), 1, "{text}");
            assert_eq!(rows(&query, &data, &ex("b")).len(), 0, "{text}");
        }
    }

    #[test]
    fn prebinding_restricts_optional_and_subqueries_to_the_focus() {
        let data = data();
        for text in [
            "SELECT $this WHERE { OPTIONAL { $this ex:p ?v } FILTER (!bound(?v)) }",
            "SELECT $this WHERE { OPTIONAL { { OPTIONAL { $this ex:p ?v } } } FILTER (!bound(?v)) }",
            "SELECT $this WHERE { FILTER NOT EXISTS { $this ex:p ?v } }",
            "SELECT $this WHERE { OPTIONAL { { SELECT $this ?v WHERE { $this ex:p ?v } LIMIT 1 } } FILTER (!bound(?v)) }",
            "SELECT $this WHERE { OPTIONAL { { SELECT $this (SAMPLE(?o) AS ?v) WHERE { $this ex:p ?o } GROUP BY $this HAVING (COUNT(?o) > 0) ORDER BY $this LIMIT 1 } } FILTER (!bound(?v)) }",
            "SELECT $this WHERE { OPTIONAL { $this (ex:p|ex:nothing) ?v } FILTER (!bound(?v)) }",
        ] {
            let query = select(text);
            assert_eq!(rows(&query, &data, &ex("a")).len(), 0, "{text}");
            assert_eq!(rows(&query, &data, &ex("b")).len(), 1, "{text}");
            let (with, without) = blanks(&data);
            assert_eq!(rows(&query, &data, &with).len(), 0, "{text} (blank)");
            assert_eq!(rows(&query, &data, &without).len(), 1, "{text} (blank)");
        }
    }

    #[test]
    fn a_prebound_blank_node_is_that_very_node() {
        let data = data();
        let (with, without) = blanks(&data);
        let query = select("SELECT $this ?v WHERE { $this ex:p ?v }");
        let found = rows(&query, &data, &with);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].get("this"), Some(&with));
        assert!(rows(&query, &data, &without).is_empty());

        // It is a blank node to every function, and equal only to itself.
        let query = select(
            "SELECT $this WHERE { ?holder ex:has ?node FILTER (isBlank($this) && !isIRI($this) && ?node = $this && sameTerm(?node, $this)) }",
        );
        assert_eq!(rows(&query, &data, &with).len(), 1);
        assert_eq!(rows(&query, &data, &ex("a")).len(), 0);

        // It cannot match in predicate position.
        let query = select("SELECT $this WHERE { OPTIONAL { ex:a $this ?o } FILTER (!bound(?o)) }");
        assert_eq!(rows(&query, &data, &with).len(), 1);
        let p = ex("p");
        assert_eq!(rows(&query, &data, &p).len(), 0);
    }

    #[test]
    fn prebinds_literals_and_triple_terms() {
        let data = data();
        let query = select("SELECT ?s WHERE { ?s ex:about $this }");
        let triple = data.object(&ex("s"), "http://ex/about").unwrap();
        assert_eq!(rows(&query, &data, &triple).len(), 1);
        let query = select("SELECT ?s WHERE { ?s ex:p $this }");
        let one = data.object(&ex("a"), "http://ex/p").unwrap();
        let found = rows(&query, &data, &one);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].get("s"), Some(&ex("a")));
        // A triple term with a blank node inside keeps that node.
        let blank = parse_turtle(
            "@prefix ex: <http://ex/> . ex:s ex:about <<( _:x ex:p 2 )>> . _:x ex:p 2 .",
            None,
        )
        .unwrap();
        let triple = blank.object(&ex("s"), "http://ex/about").unwrap();
        let query = select(
            "SELECT ?s $this ?inner WHERE { ?s ex:about $this BIND (SUBJECT($this) AS ?inner) ?inner ex:p 2 }",
        );
        let found = rows(&query, &blank, &triple);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].get("this"), Some(&triple));
        assert!(found[0].get("inner").is_some_and(Term::is_blank_node));
        // A literal is never a subject.
        let query = select("SELECT ?o WHERE { $this ex:p ?o }");
        assert!(rows(&query, &data, &one).is_empty());
    }

    #[test]
    fn rejects_what_prebinding_does_not_allow() {
        let prefixes = [("ex".to_owned(), EX.to_owned())];
        for (text, needle) in [
            (
                "SELECT $this WHERE { $this ?p ?o MINUS { $this ?p 1 } }",
                "MINUS",
            ),
            ("SELECT $this WHERE { VALUES $this { ex:a } }", "VALUES"),
            ("SELECT $this WHERE { BIND (true AS $this) }", "AS"),
            ("SELECT $this (1 AS ?value) WHERE { }", "AS"),
            (
                "SELECT $this WHERE { SERVICE <http://ex/s> { ?a ?b ?c } }",
                "SERVICE",
            ),
            ("SELECT $this WHERE { $PATH ex:p ?o }", "$PATH"),
            (
                "SELECT $this WHERE { $this ex:p ?o FILTER (bound($PATH)) }",
                "$PATH",
            ),
            ("SELECT $this WHERE { $this ?p", "valid SPARQL"),
            (
                "SELECT $this WHERE { $this nope:p ?o }",
                "prefix is used that is not declared",
            ),
            ("ASK { $this ?p ?o }", "SELECT"),
            (
                "SELECT $this FROM <http://ex/g> WHERE { $this ?p ?o }",
                "FROM",
            ),
        ] {
            let error = Query::parse(
                text,
                &prefixes,
                Form::Select,
                &["this", "value"],
                &Declared::new(),
            )
            .unwrap_err();
            assert!(error.message.contains(needle), "{text}: {}", error.message);
            assert_eq!(error.unsupported, needle == "FROM", "{text}");
        }
        // A function the evaluator does not have is unsupported, a cast is fine.
        let error = Query::parse(
            "SELECT $this WHERE { BIND (ex:f(1) AS ?x) }",
            &prefixes,
            Form::Select,
            &["this"],
            &Declared::new(),
        )
        .unwrap_err();
        assert!(error.unsupported && error.message.contains("http://ex/f"));
        let cast = "PREFIX xsd: <http://www.w3.org/2001/XMLSchema#> SELECT $this WHERE { FILTER (xsd:integer('1') = 1 && xsd:date('2026-01-02') < xsd:date('2026-01-03')) }";
        assert_eq!(rows(&select(cast), &data(), &ex("a")).len(), 1);
        // VALUES and sub-selects are fine when they leave pre-bound variables alone.
        let query = select("SELECT $this WHERE { VALUES ?local { 1 } FILTER (?local = 1) }");
        assert_eq!(rows(&query, &data(), &ex("a")).len(), 1);
    }

    #[test]
    fn substitutes_the_path() {
        let data = data();
        let query = select("SELECT $this ?value WHERE { $this $PATH ?value }");
        let q = named("http://ex/q");
        let direct = query.with_path(&Path::Predicate(q.clone()));
        let found = rows(&direct, &data, &ex("a"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].get("value"), Some(&ex("b")));
        let twice = query.with_path(&Path::Sequence(vec![
            Path::Predicate(q.clone()),
            Path::Predicate(q.clone()),
        ]));
        let found = rows(&twice, &data, &ex("a"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].get("value"), Some(&ex("c")));
        let back = query.with_path(&Path::Inverse(Box::new(Path::Predicate(q))));
        let found = rows(&back, &data, &ex("c"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].get("value"), Some(&ex("b")));
        // Without a path, $PATH is an ordinary variable.
        assert_eq!(rows(&query, &data, &ex("a")).len(), 2);
    }

    #[test]
    fn query_prefixes_override_declared_ones() {
        let query = select("PREFIX ex: <http://other/> SELECT $this WHERE { $this ex:p ?o }");
        assert!(rows(&query, &data(), &ex("a")).is_empty());
        assert_eq!(query.projected(), ["this"]);
        assert!(query.projects("this") && !query.projects("o"));
    }
}
