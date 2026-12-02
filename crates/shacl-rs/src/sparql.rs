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

use spareval::{QueryEvaluator, QueryResults};
use spargebra::SparqlParser;
use spargebra::algebra::{
    AggregateExpression, Expression, Function, GraphPattern, OrderExpression,
    PropertyPathExpression,
};
use spargebra::term::{
    GroundTerm, GroundTriple, NamedNodePattern, TermPattern, TriplePattern, Variable,
};

use crate::path::Path;
use crate::rdf::query::skolem_iri;
use crate::rdf::{Graph, NamedOrBlankNode, Term};
use crate::vocab::xsd;

/// True: this build can run SPARQL queries.
pub(crate) const AVAILABLE: bool = true;

/// Name of the variable that stands for the path of a property shape.
const PATH: &str = "PATH";

/// The functions with an IRI as name that the evaluator knows: the casts.
/// Functions declared in a shapes graph are not implemented.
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

/// The two query forms SHACL uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Select,
    Ask,
}

/// A query from a shapes graph, parsed and checked.
#[derive(Clone, Debug)]
pub(crate) struct Query {
    query: spargebra::Query,
    /// The variables of the SELECT clause, in order.
    projected: Vec<String>,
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
    /// be pre-bound when the query runs.
    pub fn parse(
        text: &str,
        prefixes: &[(String, String)],
        form: Form,
        prebound: &[&str],
    ) -> Result<Self, QueryError> {
        let mut parser = SparqlParser::new();
        for (prefix, namespace) in prefixes {
            parser = parser.with_prefix(prefix, namespace).map_err(|e| {
                QueryError::invalid(format!(
                    "the namespace <{namespace}> of prefix \"{prefix}\" is not an IRI: {e}"
                ))
            })?;
        }
        let query = parser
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
            ) => (pattern, dataset),
            (_, Form::Select) => {
                return Err(QueryError::invalid("the query must be a SELECT query"));
            }
            (_, Form::Ask) => return Err(QueryError::invalid("the query must be an ASK query")),
        };
        if dataset.is_some() {
            return Err(QueryError::unsupported(
                "FROM and FROM NAMED are not supported: queries run against the data graph",
            ));
        }
        check_pattern(pattern, prebound)?;
        let projected = projection(pattern);
        Ok(Self { query, projected })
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
        *pattern = map_pattern(std::mem::take(pattern), &|leaf| {
            substitute_path(leaf, &expression)
        });
        copy
    }

    /// Runs the query over `data` with the given variables pre-bound.
    fn run<'a>(
        &self,
        data: &'a Graph,
        bindings: &[(&str, &Term)],
    ) -> Result<QueryResults<'a>, String> {
        let mut query = self.query.clone();
        if !bindings.is_empty() {
            let variables: Vec<Variable> = bindings
                .iter()
                .map(|(name, _)| Variable::new_unchecked(*name))
                .collect();
            let row: Vec<Option<GroundTerm>> = bindings
                .iter()
                .map(|(_, term)| Some(ground(term)))
                .collect();
            let pattern = pattern_of(&mut query);
            *pattern = map_pattern(std::mem::take(pattern), &|leaf| {
                insert_values(leaf, &variables, &row)
            });
        }
        QueryEvaluator::new()
            .prepare(&query)
            .execute(data.query_dataset())
            .map_err(|e| e.to_string())
    }

    /// The solutions of a SELECT query.
    pub fn select(
        &self,
        data: &Graph,
        bindings: &[(&str, &Term)],
    ) -> Result<Vec<Solution>, String> {
        let QueryResults::Solutions(solutions) = self.run(data, bindings)? else {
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
    pub fn ask(&self, data: &Graph, bindings: &[(&str, &Term)]) -> Result<bool, String> {
        match self.run(data, bindings)? {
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

/// Rebuilds a pattern, passing every basic graph pattern, path pattern and
/// `GRAPH` pattern through `leaf`, including the ones inside `EXISTS`.
fn map_pattern(pattern: GraphPattern, leaf: &dyn Fn(GraphPattern) -> GraphPattern) -> GraphPattern {
    use GraphPattern as P;
    let sub = |p: Box<P>| Box::new(map_pattern(*p, leaf));
    let expr = |e: Expression| map_expression(e, leaf);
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

fn map_expression(
    expression: Expression,
    leaf: &dyn Fn(GraphPattern) -> GraphPattern,
) -> Expression {
    use Expression as E;
    let sub = |e: Box<E>| Box::new(map_expression(*e, leaf));
    let all =
        |list: Vec<E>| -> Vec<E> { list.into_iter().map(|e| map_expression(e, leaf)).collect() };
    match expression {
        E::NamedNode(_) | E::Literal(_) | E::Variable(_) | E::Bound(_) => expression,
        E::Exists(pattern) => E::Exists(Box::new(map_pattern(*pattern, leaf))),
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
        E::FunctionCall(function, arguments) => E::FunctionCall(function, all(arguments)),
    }
}

// The restrictions on queries that run with pre-bound variables.

fn misplaced_path() -> QueryError {
    QueryError::invalid("$PATH may only be used as the predicate of a triple pattern")
}

fn check_variable(variable: &Variable) -> Checked {
    if variable.as_str() == PATH {
        return Err(misplaced_path());
    }
    Ok(())
}

/// A subject or object: `$PATH` must not appear in it, at any depth.
fn check_term(term: &TermPattern) -> Checked {
    match term {
        TermPattern::Variable(variable) => check_variable(variable),
        TermPattern::Triple(triple) => {
            if is_path_variable(&triple.predicate) {
                return Err(misplaced_path());
            }
            check_term(&triple.subject)?;
            check_term(&triple.object)
        }
        _ => Ok(()),
    }
}

fn check_pattern(pattern: &GraphPattern, prebound: &[&str]) -> Checked {
    use GraphPattern as P;
    let is_prebound = |variable: &Variable| prebound.contains(&variable.as_str());
    let assigned = |variable: &Variable| -> Checked {
        check_variable(variable)?;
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
                check_term(&triple.subject)?;
                check_term(&triple.object)?;
            }
            Ok(())
        }
        P::Path {
            subject, object, ..
        } => {
            check_term(subject)?;
            check_term(object)
        }
        P::Minus { .. } => Err(QueryError::invalid(
            "MINUS is not allowed in a query with pre-bound variables",
        )),
        // SHACL lets a processor refuse SERVICE, and requires a failure then.
        P::Service { .. } => Err(QueryError::invalid("SERVICE is not supported")),
        P::Values { variables, .. } => {
            for variable in variables {
                check_variable(variable)?;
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
            if is_path_variable(name) {
                return Err(misplaced_path());
            }
            check_pattern(inner, prebound)
        }
        P::Join { left, right } | P::Union { left, right } | P::Lateral { left, right } => {
            check_pattern(left, prebound)?;
            check_pattern(right, prebound)
        }
        P::LeftJoin {
            left,
            right,
            expression,
        } => {
            check_pattern(left, prebound)?;
            check_pattern(right, prebound)?;
            match expression {
                Some(expression) => check_expression(expression, prebound),
                None => Ok(()),
            }
        }
        P::Filter { expr, inner } => {
            check_expression(expr, prebound)?;
            check_pattern(inner, prebound)
        }
        P::Extend {
            inner,
            variable,
            expression,
        } => {
            assigned(variable)?;
            check_expression(expression, prebound)?;
            check_pattern(inner, prebound)
        }
        P::OrderBy { inner, expression } => {
            for order in expression {
                let (OrderExpression::Asc(e) | OrderExpression::Desc(e)) = order;
                check_expression(e, prebound)?;
            }
            check_pattern(inner, prebound)
        }
        P::Project { inner, .. }
        | P::Distinct { inner }
        | P::Reduced { inner }
        | P::Slice { inner, .. } => check_pattern(inner, prebound),
        P::Group {
            inner,
            variables,
            aggregates,
        } => {
            for variable in variables {
                check_variable(variable)?;
            }
            for (variable, aggregate) in aggregates {
                assigned(variable)?;
                if let AggregateExpression::FunctionCall { expr, .. } = aggregate {
                    check_expression(expr, prebound)?;
                }
            }
            check_pattern(inner, prebound)
        }
    }
}

fn check_expression(expression: &Expression, prebound: &[&str]) -> Checked {
    use Expression as E;
    let check = |e: &E| check_expression(e, prebound);
    match expression {
        E::NamedNode(_) | E::Literal(_) => Ok(()),
        E::Variable(variable) | E::Bound(variable) => check_variable(variable),
        E::Exists(pattern) => check_pattern(pattern, prebound),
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
        E::FunctionCall(Function::Custom(name), _) if !CASTS.contains(&name.as_str()) => {
            Err(QueryError::unsupported(format!(
                "the function <{}> is not available: SPARQL functions declared in a shapes graph are not implemented",
                name.as_str()
            )))
        }
        E::Coalesce(list) | E::FunctionCall(_, list) => list.iter().try_for_each(check),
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
        Query::parse(text, &prefixes, Form::Select, &["this"]).unwrap()
    }

    fn rows(query: &Query, data: &Graph, this: &Term) -> Vec<Solution> {
        query.select(data, &[("this", this)]).unwrap()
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
            let error =
                Query::parse(text, &prefixes, Form::Select, &["this", "value"]).unwrap_err();
            assert!(error.message.contains(needle), "{text}: {}", error.message);
            assert_eq!(error.unsupported, needle == "FROM", "{text}");
        }
        // A function the evaluator does not have is unsupported, a cast is fine.
        let error = Query::parse(
            "SELECT $this WHERE { BIND (ex:f(1) AS ?x) }",
            &prefixes,
            Form::Select,
            &["this"],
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
